use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::dto::pipeline::{
    ApplyRolePresetRequest, CreatePipelineRunRequest, CreatePipelineSliceRequest,
    CreateSliceWorktreeRequest, GuardrailTemplateDto, MergeArchiveSliceRequest, MergeDryRunDto,
    PipelineFindingDto, PipelineFindingInput, PipelineReviewDto, PipelineRoleProfileDto,
    PipelineRunDetailDto, PipelineRunDto, PipelineSliceDto, PreflightReportDto,
    RecordDesignDecisionRequest, RequestSliceReworkRequest, RolePrecisionStatsDto,
    SliceConflictOverlapDto, SliceDesignOptionDto, SliceEvidenceItemDto, SliceMainVerifyDto,
    SpawnCleanupSliceRequest, SubmitMainVerifyRequest, SubmitRunAuditRequest,
    SubmitSliceEvidenceRequest, SubmitSliceReviewRequest, TriageReviewRequest,
    UpdatePipelineRunRequest, UpdatePipelineSliceRequest, UpdateRoleProfileRequest,
    WorktreeSessionCandidateDto,
};
use crate::error::{WpError, WpResult};
use crate::git::run_git_bytes;
use crate::pipeline_gate::run_preflight_gate;
use crate::projects::{normalize_path_key, resolve_project};

const VALID_ROLES: &[&str] = &[
    "orchestrator",
    "implementer",
    "reviewer_frontend",
    "reviewer_backend",
    "auditor_hygiene",
    "verifier_triage",
];

fn is_readonly_enforced_role(role_key: &str) -> bool {
    matches!(
        role_key,
        "reviewer_frontend" | "reviewer_backend" | "auditor_hygiene" | "verifier_triage"
    )
}

fn slugify(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "slice".to_string()
    } else {
        trimmed
    }
}

fn validate_safe_rel_path(raw: &str) -> WpResult<String> {
    let clean = raw.trim().replace('\\', "/");
    if clean.is_empty() || clean.starts_with('/') || clean.contains("..") {
        return Err(WpError::PathSafety(format!(
            "Unsafe relative path: '{raw}'"
        )));
    }
    if clean.len() >= 2 && clean.as_bytes()[1] == b':' {
        return Err(WpError::PathSafety(format!(
            "Drive-prefixed path is not allowed: '{raw}'"
        )));
    }
    Ok(clean)
}

fn validate_git_ref_name(raw: &str, label: &str) -> WpResult<String> {
    let clean = raw.trim();
    if clean.is_empty()
        || clean.len() > 160
        || clean.starts_with('-')
        || clean.contains("..")
        || clean.chars().any(|c| {
            c.is_whitespace() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\' | '\0')
        })
    {
        return Err(WpError::Validation(format!("Invalid {label} '{raw}'")));
    }
    Ok(clean.to_string())
}

fn model_family(model: &str) -> Option<&'static str> {
    let low = model.trim().to_ascii_lowercase();
    if low.is_empty() || low == "auto" {
        return None;
    }
    if low.contains("claude") {
        Some("claude")
    } else if low.contains("gemini") {
        Some("gemini")
    } else if low.contains("gpt")
        || low.contains("codex")
        || low.starts_with("o1")
        || low.starts_with("o3")
        || low.starts_with("o4")
    {
        Some("openai")
    } else if low.contains("deepseek") {
        Some("deepseek")
    } else if low.contains("qwen") {
        Some("qwen")
    } else {
        None
    }
}

fn json_vec_str(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn compute_precision_stats_by_role(
    conn: &Connection,
) -> WpResult<HashMap<String, Vec<RolePrecisionStatsDto>>> {
    let mut stmt = conn.prepare(
        "SELECT r.role_key, r.reviewer_model, r.id, f.triage_status
         FROM pipeline_reviews r
         LEFT JOIN pipeline_findings f ON f.review_id = r.id
         WHERE r.reviewer_model != ''",
    )?;
    struct Acc {
        reviews: HashSet<String>,
        total_findings: usize,
        verified_true: usize,
        false_positive: usize,
    }
    let mut map: HashMap<(String, String), Acc> = HashMap::new();
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row_res in rows {
        let (role_key, model, review_id, triage_opt) = row_res?;
        let entry = map.entry((role_key, model)).or_insert_with(|| Acc {
            reviews: HashSet::new(),
            total_findings: 0,
            verified_true: 0,
            false_positive: 0,
        });
        entry.reviews.insert(review_id);
        if let Some(triage) = triage_opt {
            entry.total_findings += 1;
            match triage.as_str() {
                "verified_true" | "fixed" => entry.verified_true += 1,
                "false_positive" => entry.false_positive += 1,
                _ => {}
            }
        }
    }

    let mut out: HashMap<String, Vec<RolePrecisionStatsDto>> = HashMap::new();
    for ((role_key, model_id), acc) in map {
        let denom = acc.verified_true + acc.false_positive;
        let precision_pct = if denom > 0 {
            Some(((acc.verified_true as f64 / denom as f64) * 1000.0).round() / 10.0)
        } else {
            None
        };
        out.entry(role_key)
            .or_default()
            .push(RolePrecisionStatsDto {
                model_id,
                total_reviews: acc.reviews.len(),
                total_findings: acc.total_findings,
                verified_true: acc.verified_true,
                false_positive: acc.false_positive,
                precision_pct,
            });
    }
    for vec in out.values_mut() {
        vec.sort_by(|a, b| {
            b.total_reviews
                .cmp(&a.total_reviews)
                .then_with(|| a.model_id.cmp(&b.model_id))
        });
    }
    Ok(out)
}

pub fn list_role_profiles(conn: &Connection) -> WpResult<Vec<PipelineRoleProfileDto>> {
    let stats_map = compute_precision_stats_by_role(conn)?;
    let mut stmt = conn.prepare(
        "SELECT role_key, display_name, description, capability_profile_json,
                preferred_client, execution_mode, model_id, reasoning_effort, sandbox_policy,
                fallback_chain_json, shadow_client, shadow_mode, shadow_model_id,
                shadow_reasoning_effort, system_guardrails, updated_at
         FROM pipeline_role_profiles",
    )?;
    let rows = stmt.query_map([], |row| {
        let role_key: String = row.get(0)?;
        let cap_raw: String = row.get(3)?;
        let fb_raw: String = row.get(9)?;
        Ok(PipelineRoleProfileDto {
            role_key: role_key.clone(),
            display_name: row.get(1)?,
            description: row.get(2)?,
            capability_profile: serde_json::from_str(&cap_raw).unwrap_or_default(),
            preferred_client: row.get(4)?,
            execution_mode: row.get(5)?,
            model_id: row.get(6)?,
            reasoning_effort: row.get(7)?,
            sandbox_policy: row.get(8)?,
            fallback_chain: serde_json::from_str(&fb_raw).unwrap_or_default(),
            shadow_client: row.get(10)?,
            shadow_mode: row.get(11)?,
            shadow_model_id: row.get(12)?,
            shadow_reasoning_effort: row.get(13)?,
            system_guardrails: row.get(14)?,
            precision_stats: stats_map.get(&role_key).cloned().unwrap_or_default(),
            updated_at: row.get(15)?,
        })
    })?;
    let mut items: Vec<PipelineRoleProfileDto> = rows.collect::<Result<Vec<_>, _>>()?;
    items.sort_by_key(|r| {
        VALID_ROLES
            .iter()
            .position(|k| *k == r.role_key)
            .unwrap_or(99)
    });
    Ok(items)
}

pub fn update_role_profile(
    conn: &Connection,
    role_key: &str,
    req: UpdateRoleProfileRequest,
) -> WpResult<PipelineRoleProfileDto> {
    let clean_key = role_key.trim();
    if !VALID_ROLES.contains(&clean_key) {
        return Err(WpError::NotFound(format!(
            "Pipeline role '{clean_key}' not found"
        )));
    }
    let current = list_role_profiles(conn)?
        .into_iter()
        .find(|r| r.role_key == clean_key)
        .ok_or_else(|| WpError::NotFound(format!("Pipeline role '{clean_key}' not found")))?;

    let execution_mode = req.execution_mode.unwrap_or(current.execution_mode);
    let mut sandbox_policy = req.sandbox_policy.unwrap_or(current.sandbox_policy);

    if is_readonly_enforced_role(clean_key) {
        if execution_mode == "cli_implement" {
            return Err(WpError::Validation(format!(
                "Role '{clean_key}' is strictly read-only and cannot use 'cli_implement' mode"
            )));
        }
        sandbox_policy = "readonly".to_string();
    }

    let now = Utc::now().to_rfc3339();
    let cap_json =
        serde_json::to_string(&req.capability_profile.unwrap_or(current.capability_profile))?;
    let fb_json = serde_json::to_string(&req.fallback_chain.unwrap_or(current.fallback_chain))?;

    conn.execute(
        "UPDATE pipeline_role_profiles SET
            display_name = ?1,
            description = ?2,
            capability_profile_json = ?3,
            preferred_client = ?4,
            execution_mode = ?5,
            model_id = ?6,
            reasoning_effort = ?7,
            sandbox_policy = ?8,
            fallback_chain_json = ?9,
            shadow_client = ?10,
            shadow_mode = ?11,
            shadow_model_id = ?12,
            shadow_reasoning_effort = ?13,
            system_guardrails = ?14,
            updated_at = ?15
         WHERE role_key = ?16",
        params![
            req.display_name.unwrap_or(current.display_name),
            req.description.unwrap_or(current.description),
            cap_json,
            req.preferred_client.unwrap_or(current.preferred_client),
            execution_mode,
            req.model_id.unwrap_or(current.model_id),
            req.reasoning_effort.unwrap_or(current.reasoning_effort),
            sandbox_policy,
            fb_json,
            req.shadow_client.unwrap_or(current.shadow_client),
            req.shadow_mode.unwrap_or(current.shadow_mode),
            req.shadow_model_id.unwrap_or(current.shadow_model_id),
            req.shadow_reasoning_effort
                .unwrap_or(current.shadow_reasoning_effort),
            req.system_guardrails.unwrap_or(current.system_guardrails),
            now,
            clean_key,
        ],
    )?;

    list_role_profiles(conn)?
        .into_iter()
        .find(|r| r.role_key == clean_key)
        .ok_or_else(|| WpError::NotFound(format!("Pipeline role '{clean_key}' disappeared")))
}

pub fn apply_role_preset(
    conn: &Connection,
    req: ApplyRolePresetRequest,
) -> WpResult<Vec<PipelineRoleProfileDto>> {
    let now = Utc::now().to_rfc3339();
    let updates: Vec<(&str, &str, &str, &str)> = match req.preset.trim() {
        "balanced_split" => vec![
            ("orchestrator", "claude", "cli_readonly", "high"),
            ("implementer", "ecpa_api", "cli_implement", "high"),
            ("reviewer_frontend", "claude", "cli_readonly", "high"),
            ("reviewer_backend", "codex", "cli_readonly", "max"),
            ("auditor_hygiene", "codex", "cli_readonly", "max"),
            ("verifier_triage", "claude", "cli_readonly", "high"),
        ],
        "cli_readonly_first" => vec![
            ("orchestrator", "claude", "cli_readonly", "high"),
            ("implementer", "codex", "cli_implement", "high"),
            ("reviewer_frontend", "claude", "cli_readonly", "high"),
            ("reviewer_backend", "codex", "cli_readonly", "xhigh"),
            ("auditor_hygiene", "codex", "cli_readonly", "max"),
            ("verifier_triage", "claude", "cli_readonly", "high"),
        ],
        "ecpa_hybrid" => vec![
            ("orchestrator", "antigravity", "manual_dispatch", "high"),
            ("implementer", "ecpa_api", "ecpa_api", "high"),
            ("reviewer_frontend", "ecpa_api", "ecpa_api", "high"),
            ("reviewer_backend", "codex", "cli_readonly", "max"),
            ("auditor_hygiene", "ecpa_api", "ecpa_api", "high"),
            ("verifier_triage", "claude", "cli_readonly", "high"),
        ],
        other => {
            return Err(WpError::Validation(format!(
                "Unsupported pipeline preset '{other}'"
            )));
        }
    };

    for (role_key, client, mode, effort) in updates {
        conn.execute(
            "UPDATE pipeline_role_profiles
             SET preferred_client = ?1, execution_mode = ?2, reasoning_effort = ?3, updated_at = ?4
             WHERE role_key = ?5",
            params![client, mode, effort, now, role_key],
        )?;
    }

    list_role_profiles(conn)
}

fn fetch_run_row(conn: &Connection, run_id: &str) -> WpResult<PipelineRunDto> {
    conn.query_row(
        "SELECT r.id, r.project_id, p.name, p.local_path, r.title, r.tier,
                r.plan_doc_path, r.base_branch, r.completed_slices_since_audit,
                r.audit_cadence, r.status, r.created_at, r.updated_at,
                (SELECT COUNT(*) FROM pipeline_slices s WHERE s.run_id = r.id) AS total_cnt,
                (SELECT COUNT(*) FROM pipeline_slices s WHERE s.run_id = r.id AND s.status = 'merged_archived') AS merged_cnt
         FROM pipeline_runs r
         JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?1",
        [run_id],
        |row| {
            let completed: i64 = row.get(8)?;
            let cadence: i64 = row.get(9)?;
            Ok(PipelineRunDto {
                id: row.get(0)?,
                project_id: row.get(1)?,
                project_name: row.get(2)?,
                project_local_path: row.get(3)?,
                title: row.get(4)?,
                tier: row.get(5)?,
                plan_doc_path: row.get(6)?,
                base_branch: row.get(7)?,
                completed_slices_since_audit: completed,
                audit_cadence: cadence,
                audit_due: cadence > 0 && completed >= cadence,
                status: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
                slices_total: row.get::<_, i64>(13)?.max(0) as usize,
                slices_merged: row.get::<_, i64>(14)?.max(0) as usize,
            })
        },
    )
    .optional()?
    .ok_or_else(|| WpError::NotFound(format!("Pipeline run '{run_id}' not found")))
}

pub fn list_runs(conn: &Connection, project_id: Option<&str>) -> WpResult<Vec<PipelineRunDto>> {
    let sql_all = "SELECT r.id, r.project_id, p.name, p.local_path, r.title, r.tier,
                          r.plan_doc_path, r.base_branch, r.completed_slices_since_audit,
                          r.audit_cadence, r.status, r.created_at, r.updated_at,
                          (SELECT COUNT(*) FROM pipeline_slices s WHERE s.run_id = r.id),
                          (SELECT COUNT(*) FROM pipeline_slices s WHERE s.run_id = r.id AND s.status = 'merged_archived')
                   FROM pipeline_runs r
                   JOIN projects p ON p.id = r.project_id
                   ORDER BY r.updated_at DESC";
    let sql_proj = "SELECT r.id, r.project_id, p.name, p.local_path, r.title, r.tier,
                           r.plan_doc_path, r.base_branch, r.completed_slices_since_audit,
                           r.audit_cadence, r.status, r.created_at, r.updated_at,
                           (SELECT COUNT(*) FROM pipeline_slices s WHERE s.run_id = r.id),
                           (SELECT COUNT(*) FROM pipeline_slices s WHERE s.run_id = r.id AND s.status = 'merged_archived')
                    FROM pipeline_runs r
                    JOIN projects p ON p.id = r.project_id
                    WHERE r.project_id = ?1
                    ORDER BY r.updated_at DESC";

    let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<PipelineRunDto> {
        let completed: i64 = row.get(8)?;
        let cadence: i64 = row.get(9)?;
        Ok(PipelineRunDto {
            id: row.get(0)?,
            project_id: row.get(1)?,
            project_name: row.get(2)?,
            project_local_path: row.get(3)?,
            title: row.get(4)?,
            tier: row.get(5)?,
            plan_doc_path: row.get(6)?,
            base_branch: row.get(7)?,
            completed_slices_since_audit: completed,
            audit_cadence: cadence,
            audit_due: cadence > 0 && completed >= cadence,
            status: row.get(10)?,
            created_at: row.get(11)?,
            updated_at: row.get(12)?,
            slices_total: row.get::<_, i64>(13)?.max(0) as usize,
            slices_merged: row.get::<_, i64>(14)?.max(0) as usize,
        })
    };

    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(sql_proj)?;
        let rows = stmt.query_map([pid], map_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    } else {
        let mut stmt = conn.prepare(sql_all)?;
        let rows = stmt.query_map([], map_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

pub fn create_run(
    conn: &Connection,
    stale_days: u32,
    req: CreatePipelineRunRequest,
) -> WpResult<PipelineRunDetailDto> {
    let project = resolve_project(conn, stale_days, &req.project_id)?;
    let title = req.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 160 {
        return Err(WpError::Validation(
            "Pipeline run title must be 1..=160 characters".to_string(),
        ));
    }
    let tier = req
        .tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("standard")
        .to_string();
    let base_branch = match req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(b) => validate_git_ref_name(b, "base_branch")?,
        None => detect_default_branch(project.local_path.as_deref())
            .unwrap_or_else(|| "main".to_string()),
    };
    let cadence = req.audit_cadence.unwrap_or(4).clamp(1, 20);
    let slug = slugify(&title, 40);
    let plan_doc_path = match req
        .plan_doc_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => validate_safe_rel_path(p)?,
        None => format!(".workflow/plans/{slug}.md"),
    };

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO pipeline_runs
            (id, project_id, title, tier, plan_doc_path, base_branch, completed_slices_since_audit, audit_cadence, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, 'active', ?8, ?8)",
        params![id, project.id, title, tier, plan_doc_path, base_branch, cadence, now],
    )?;

    get_run_detail(conn, &id)
}

pub fn update_run(
    conn: &Connection,
    run_id: &str,
    req: UpdatePipelineRunRequest,
) -> WpResult<PipelineRunDto> {
    let cur = fetch_run_row(conn, run_id)?;
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(cur.title);
    let tier = req.tier.unwrap_or(cur.tier);
    let base_branch = match req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(b) => validate_git_ref_name(b, "base_branch")?,
        None => cur.base_branch,
    };
    let cadence = req.audit_cadence.unwrap_or(cur.audit_cadence).clamp(1, 20);
    let status = req.status.unwrap_or(cur.status);
    let plan_doc_path = match req
        .plan_doc_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => validate_safe_rel_path(p)?,
        None => cur.plan_doc_path,
    };
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_runs SET title = ?1, tier = ?2, base_branch = ?3, audit_cadence = ?4, status = ?5, plan_doc_path = ?6, updated_at = ?7 WHERE id = ?8",
        params![title, tier, base_branch, cadence, status, plan_doc_path, now, run_id],
    )?;
    fetch_run_row(conn, run_id)
}

pub fn delete_run(conn: &Connection, run_id: &str) -> WpResult<()> {
    let affected = conn.execute("DELETE FROM pipeline_runs WHERE id = ?1", [run_id])?;
    if affected == 0 {
        return Err(WpError::NotFound(format!(
            "Pipeline run '{run_id}' not found"
        )));
    }
    Ok(())
}

fn detect_default_branch(repo_path: Option<&str>) -> Option<String> {
    let root = Path::new(repo_path?);
    if !root.is_dir() {
        return None;
    }
    if let Ok((true, out, _)) = run_git_bytes(root, &["symbolic-ref", "--short", "HEAD"], None) {
        let s = String::from_utf8_lossy(&out).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

fn load_findings_for_reviews(
    conn: &Connection,
    review_ids: &[String],
) -> WpResult<HashMap<String, Vec<PipelineFindingDto>>> {
    let mut map: HashMap<String, Vec<PipelineFindingDto>> = HashMap::new();
    if review_ids.is_empty() {
        return Ok(map);
    }
    let mut stmt = conn.prepare(
        "SELECT id, review_id, slice_id, severity, category, file_path, line_start, line_end,
                title, detail, evidence_snippet, fix_hint, grounding_status, triage_status,
                triage_note, verified_by_session_id, spawned_slice_id
         FROM pipeline_findings
         WHERE review_id = ?1
         ORDER BY created_at ASC, id ASC",
    )?;
    for rid in review_ids {
        let rows = stmt.query_map([rid], |row| {
            Ok(PipelineFindingDto {
                id: row.get(0)?,
                review_id: row.get(1)?,
                slice_id: row.get(2)?,
                severity: row.get(3)?,
                category: row.get(4)?,
                file: row.get(5)?,
                line: row.get(6)?,
                line_end: row.get(7)?,
                summary: row.get(8)?,
                detail: row.get(9)?,
                evidence_snippet: row.get(10)?,
                suggestion: row.get(11)?,
                grounding_status: row.get(12)?,
                status: row.get(13)?,
                triage_note: row.get(14)?,
                verified_by_session_id: row.get(15)?,
                spawned_slice_id: row.get(16)?,
            })
        })?;
        map.insert(rid.clone(), rows.collect::<Result<Vec<_>, _>>()?);
    }
    Ok(map)
}

fn load_reviews_where(
    conn: &Connection,
    where_clause: &str,
    param_val: &str,
) -> WpResult<Vec<PipelineReviewDto>> {
    let sql = format!(
        "SELECT id, run_id, slice_id, review_kind, role_key, reviewer_client, reviewer_mode,
                reviewer_model, reviewer_reasoning_effort, reviewer_session_id, reviewed_commit_sha,
                is_shadow, same_family_warning, verdict, summary, raw_output, duration_ms, created_at
         FROM pipeline_reviews
         WHERE {where_clause}
         ORDER BY created_at ASC"
    );
    struct RawReviewRow {
        id: String,
        run_id: String,
        slice_id: Option<String>,
        review_kind: String,
        role_key: String,
        reviewer_client: String,
        reviewer_mode: String,
        reviewer_model: String,
        reviewer_reasoning: String,
        reviewer_session_id: Option<String>,
        reviewed_commit_sha: Option<String>,
        is_shadow: bool,
        same_family_warning: bool,
        verdict: String,
        summary: String,
        raw_output: String,
        duration_ms: i64,
        created_at: String,
    }
    let mut stmt = conn.prepare(&sql)?;
    let raw_rows: Vec<RawReviewRow> = stmt
        .query_map([param_val], |r| {
            Ok(RawReviewRow {
                id: r.get(0)?,
                run_id: r.get(1)?,
                slice_id: r.get(2)?,
                review_kind: r.get(3)?,
                role_key: r.get(4)?,
                reviewer_client: r.get(5)?,
                reviewer_mode: r.get(6)?,
                reviewer_model: r.get(7)?,
                reviewer_reasoning: r.get(8)?,
                reviewer_session_id: r.get(9)?,
                reviewed_commit_sha: r.get(10)?,
                is_shadow: r.get::<_, i64>(11)? != 0,
                same_family_warning: r.get::<_, i64>(12)? != 0,
                verdict: r.get(13)?,
                summary: r.get(14)?,
                raw_output: r.get(15)?,
                duration_ms: r.get(16)?,
                created_at: r.get(17)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let ids: Vec<String> = raw_rows.iter().map(|x| x.id.clone()).collect();
    let mut findings_map = load_findings_for_reviews(conn, &ids)?;

    let mut out = Vec::with_capacity(raw_rows.len());
    for (idx, item) in raw_rows.into_iter().enumerate() {
        let findings = findings_map.remove(&item.id).unwrap_or_default();
        out.push(PipelineReviewDto {
            id: item.id,
            run_id: item.run_id,
            slice_id: item.slice_id,
            review_kind: item.review_kind,
            reviewer_role: item.role_key,
            reviewer_client: item.reviewer_client,
            reviewer_mode: item.reviewer_mode,
            reviewer_model: item.reviewer_model,
            reviewer_reasoning: item.reviewer_reasoning,
            reviewer_session_id: item.reviewer_session_id,
            reviewed_commit_sha: item.reviewed_commit_sha,
            is_shadow: item.is_shadow,
            same_family_warning: item.same_family_warning,
            verdict: item.verdict,
            summary: item.summary,
            findings,
            raw_report_markdown: item.raw_output,
            duration_ms: item.duration_ms,
            round: (idx + 1) as i64,
            created_at: item.created_at,
        });
    }
    Ok(out)
}

struct RawSlice {
    id: String,
    run_id: String,
    seq: i64,
    title: String,
    scope_kind: String,
    contract_markdown: String,
    allowed_globs: Vec<String>,
    forbidden_globs: Vec<String>,
    depends_on: Vec<String>,
    guardrails: Vec<String>,
    acceptance_criteria: Vec<String>,
    design_options: Vec<SliceDesignOptionDto>,
    design_selected_option: String,
    design_decision_note: String,
    worktree_path: Option<String>,
    temp_branch: Option<String>,
    implementer_client: Option<String>,
    implementer_model: Option<String>,
    implementer_session_id: Option<String>,
    evidence: Vec<SliceEvidenceItemDto>,
    evidence_commit_sha: Option<String>,
    preflight_report: Option<PreflightReportDto>,
    main_verify: Option<SliceMainVerifyDto>,
    runtime_smoke_confirmed: bool,
    merge_commit_sha: Option<String>,
    archive_ref: Option<String>,
    rework_round: i64,
    required_reviews: Vec<String>,
    status: String,
    created_at: String,
    updated_at: String,
}

fn build_dispatch_prompt(
    run: &PipelineRunDto,
    slice: &RawSlice,
    reviews: &[PipelineReviewDto],
) -> String {
    let mut lines = vec![
        format!(
            "# Self-Contained Slice Task Contract — S{}: {}",
            slice.seq, slice.title
        ),
        format!(
            "- Run: {} (`{}`) | Base: `{}` | Scope: `{}`",
            run.title, run.id, run.base_branch, slice.scope_kind
        ),
        format!(
            "- Slice ID: `{}` | Rework Round: {}",
            slice.id, slice.rework_round
        ),
    ];
    if let Some(wt) = slice.worktree_path.as_deref() {
        lines.push(format!(
            "- Isolated Worktree: `{wt}` (branch `{}`)",
            slice.temp_branch.as_deref().unwrap_or("")
        ));
    }
    if !slice.allowed_globs.is_empty() {
        lines.push(format!(
            "- Allowed File Scope: {}",
            slice.allowed_globs.join(", ")
        ));
    }
    if !slice.design_selected_option.is_empty() {
        lines.push(format!(
            "- Approved Visual Direction: `{}` ({})",
            slice.design_selected_option, slice.design_decision_note
        ));
    }
    if !slice.guardrails.is_empty() {
        lines.push(String::new());
        lines.push("## Engineering Guardrails".to_string());
        for g in &slice.guardrails {
            lines.push(format!("- {g}"));
        }
    }
    if !slice.contract_markdown.trim().is_empty() {
        lines.push(String::new());
        lines.push("## Contract Details".to_string());
        lines.push(slice.contract_markdown.trim().to_string());
    }
    if slice.rework_round > 0 {
        let mut rework_items = Vec::new();
        for rev in reviews
            .iter()
            .filter(|r| !r.is_shadow && r.verdict == "changes_requested")
        {
            for f in rev
                .findings
                .iter()
                .filter(|f| f.status != "false_positive" && f.status != "fixed")
            {
                let loc = match (&f.file, f.line) {
                    (Some(file), Some(ln)) => format!("{file}:{ln}"),
                    (Some(file), None) => file.clone(),
                    _ => "(unspecified)".to_string(),
                };
                rework_items.push(format!(
                    "- [{}] `{}` {} — {}",
                    f.severity,
                    loc,
                    f.summary,
                    f.fix_hint_display()
                ));
            }
        }
        if !rework_items.is_empty() {
            lines.push(String::new());
            lines.push("## Surgical Rework Checklist (Fix Only Verified Findings)".to_string());
            lines.extend(rework_items);
        }
    }
    lines.push(String::new());
    lines.push("## Required Delivery Evidence".to_string());
    lines.push("- Execute real verification commands in the isolated worktree with zero failures (exit_code = 0).".to_string());
    lines.push("- Report actual commands, exit code, and output excerpt via Work Flow MCP (`pipeline_submit_evidence`) or Pipeline UI.".to_string());
    lines.join("\n")
}

trait FindingDisplayExt {
    fn fix_hint_display(&self) -> &str;
}
impl FindingDisplayExt for PipelineFindingDto {
    fn fix_hint_display(&self) -> &str {
        self.suggestion.as_deref().unwrap_or(&self.detail)
    }
}

fn globs_might_overlap(a: &[String], b: &[String]) -> Vec<String> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut hits = BTreeSet::new();
    for ga in a {
        let pa = ga.trim().replace('\\', "/");
        let prefix_a = pa
            .split(['*', '?'])
            .next()
            .unwrap_or(&pa)
            .trim_end_matches('/');
        for gb in b {
            let pb = gb.trim().replace('\\', "/");
            let prefix_b = pb
                .split(['*', '?'])
                .next()
                .unwrap_or(&pb)
                .trim_end_matches('/');
            if crate::pipeline_gate::glob_match(&pa, &pb)
                || crate::pipeline_gate::glob_match(&pb, &pa)
                || (!prefix_a.is_empty()
                    && !prefix_b.is_empty()
                    && (prefix_a.starts_with(prefix_b) || prefix_b.starts_with(prefix_a)))
            {
                hits.insert(format!("{pa} <-> {pb}"));
            }
        }
    }
    hits.into_iter().collect()
}

fn load_slices_for_run(conn: &Connection, run: &PipelineRunDto) -> WpResult<Vec<PipelineSliceDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, run_id, seq, title, scope_kind, contract_markdown, allowed_globs_json,
                forbidden_globs_json, depends_on_json, guardrails_markdown, acceptance_criteria_json,
                design_options_json, design_selected_option, design_decision_note,
                worktree_path, branch_name, implementer_client, implementer_model, implementer_session_id,
                evidence_commands_json, evidence_commit_sha, preflight_report_json,
                main_verify_commands_json, runtime_smoke_confirmed, merge_commit_sha, archive_ref,
                rework_count, required_reviews_json, status, created_at, updated_at
         FROM pipeline_slices
         WHERE run_id = ?1
         ORDER BY seq ASC",
    )?;
    let raw_list: Vec<RawSlice> = stmt
        .query_map([&run.id], |r| {
            let guard_raw: String = r.get(9)?;
            let guardrails: Vec<String> = serde_json::from_str(&guard_raw).unwrap_or_else(|_| {
                guard_raw
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            });
            let pf_raw: String = r.get(21)?;
            let preflight_report: Option<PreflightReportDto> =
                if pf_raw.trim().is_empty() || pf_raw.trim() == "{}" {
                    None
                } else {
                    serde_json::from_str(&pf_raw).ok()
                };
            let mv_raw: String = r.get(22)?;
            let main_verify: Option<SliceMainVerifyDto> =
                if mv_raw.trim().is_empty() || mv_raw.trim() == "[]" {
                    None
                } else {
                    serde_json::from_str::<Vec<SliceMainVerifyDto>>(&mv_raw)
                        .ok()
                        .and_then(|v| v.into_iter().last())
                        .or_else(|| serde_json::from_str(&mv_raw).ok())
                };
            Ok(RawSlice {
                id: r.get(0)?,
                run_id: r.get(1)?,
                seq: r.get(2)?,
                title: r.get(3)?,
                scope_kind: r.get(4)?,
                contract_markdown: r.get(5)?,
                allowed_globs: json_vec_str(&r.get::<_, String>(6)?),
                forbidden_globs: json_vec_str(&r.get::<_, String>(7)?),
                depends_on: json_vec_str(&r.get::<_, String>(8)?),
                guardrails,
                acceptance_criteria: json_vec_str(&r.get::<_, String>(10)?),
                design_options: serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or_default(),
                design_selected_option: r.get(12)?,
                design_decision_note: r.get(13)?,
                worktree_path: r.get(14)?,
                temp_branch: r.get(15)?,
                implementer_client: r.get(16)?,
                implementer_model: r.get(17)?,
                implementer_session_id: r.get(18)?,
                evidence: serde_json::from_str(&r.get::<_, String>(19)?).unwrap_or_default(),
                evidence_commit_sha: r.get(20)?,
                preflight_report,
                main_verify,
                runtime_smoke_confirmed: r.get::<_, i64>(23)? != 0,
                merge_commit_sha: r.get(24)?,
                archive_ref: r.get(25)?,
                rework_round: r.get(26)?,
                required_reviews: json_vec_str(&r.get::<_, String>(27)?),
                status: r.get(28)?,
                created_at: r.get(29)?,
                updated_at: r.get(30)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut out = Vec::with_capacity(raw_list.len());
    for idx in 0..raw_list.len() {
        let s = &raw_list[idx];
        let reviews = load_reviews_where(conn, "slice_id = ?1", &s.id)?;
        let mut conflict_overlaps = Vec::new();
        if s.status != "merged_archived" {
            for (jdx, other) in raw_list.iter().enumerate() {
                if idx == jdx || other.status == "merged_archived" {
                    continue;
                }
                let overlaps = globs_might_overlap(&s.allowed_globs, &other.allowed_globs);
                if !overlaps.is_empty() {
                    conflict_overlaps.push(SliceConflictOverlapDto {
                        other_slice_id: other.id.clone(),
                        other_slice_seq: other.seq,
                        other_slice_title: other.title.clone(),
                        overlapping_globs: overlaps,
                    });
                }
            }
        }
        let changed_files = s
            .preflight_report
            .as_ref()
            .map(|p| p.changed_files.clone())
            .unwrap_or_default();
        let detected_diff_scope = s
            .preflight_report
            .as_ref()
            .map(|p| p.inferred_scope_kind.clone());
        let dispatch_prompt = build_dispatch_prompt(run, s, &reviews);
        out.push(PipelineSliceDto {
            id: s.id.clone(),
            run_id: s.run_id.clone(),
            project_id: run.project_id.clone(),
            seq: s.seq,
            title: s.title.clone(),
            scope_kind: s.scope_kind.clone(),
            detected_diff_scope,
            allowed_globs: s.allowed_globs.clone(),
            forbidden_globs: s.forbidden_globs.clone(),
            depends_on: s.depends_on.clone(),
            changed_files,
            required_reviews: s.required_reviews.clone(),
            contract_markdown: s.contract_markdown.clone(),
            guardrails: s.guardrails.clone(),
            acceptance_criteria: s.acceptance_criteria.clone(),
            design_options: s.design_options.clone(),
            design_selected_option: s.design_selected_option.clone(),
            design_decision_note: s.design_decision_note.clone(),
            status: s.status.clone(),
            worktree_path: s.worktree_path.clone(),
            temp_branch: s.temp_branch.clone(),
            merge_commit_sha: s.merge_commit_sha.clone(),
            archive_ref: s.archive_ref.clone(),
            implementer_client: s.implementer_client.clone(),
            implementer_model: s.implementer_model.clone(),
            implementer_session_id: s.implementer_session_id.clone(),
            evidence_commit_sha: s.evidence_commit_sha.clone(),
            preflight_report: s.preflight_report.clone(),
            rework_round: s.rework_round,
            evidence: s.evidence.clone(),
            main_verify: s.main_verify.clone(),
            runtime_smoke_confirmed: s.runtime_smoke_confirmed,
            reviews,
            conflict_overlaps,
            dispatch_prompt,
            created_at: s.created_at.clone(),
            updated_at: s.updated_at.clone(),
        });
    }
    Ok(out)
}

pub fn get_run_detail(conn: &Connection, run_id: &str) -> WpResult<PipelineRunDetailDto> {
    let run = fetch_run_row(conn, run_id)?;
    let slices = load_slices_for_run(conn, &run)?;
    let run_audits = load_reviews_where(conn, "run_id = ?1 AND slice_id IS NULL", run_id)?;
    let roles = list_role_profiles(conn)?;
    Ok(PipelineRunDetailDto {
        run,
        slices,
        run_audits,
        roles,
    })
}

pub fn get_slice_dto(conn: &Connection, slice_id: &str) -> WpResult<PipelineSliceDto> {
    let run_id: String = conn
        .query_row(
            "SELECT run_id FROM pipeline_slices WHERE id = ?1",
            [slice_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| WpError::NotFound(format!("Pipeline slice '{slice_id}' not found")))?;
    let run = fetch_run_row(conn, &run_id)?;
    load_slices_for_run(conn, &run)?
        .into_iter()
        .find(|s| s.id == slice_id)
        .ok_or_else(|| WpError::NotFound(format!("Pipeline slice '{slice_id}' not found")))
}

pub fn create_slice(
    conn: &Connection,
    run_id: &str,
    req: CreatePipelineSliceRequest,
) -> WpResult<PipelineSliceDto> {
    let _ = fetch_run_row(conn, run_id)?;
    let title = req.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 160 {
        return Err(WpError::Validation(
            "Slice title must be 1..=160 characters".to_string(),
        ));
    }
    let scope_kind = req
        .scope_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("fullstack")
        .to_string();

    let next_seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM pipeline_slices WHERE run_id = ?1",
        [run_id],
        |r| r.get(0),
    )?;

    let required_reviews = match scope_kind.as_str() {
        "frontend" | "design_mockup" => vec!["frontend".to_string()],
        "backend" => vec!["backend".to_string()],
        _ => vec!["frontend".to_string(), "backend".to_string()],
    };

    let guardrails = req.guardrails.unwrap_or_else(|| {
        vec![
            "Never introduce hardcoded secrets, host paths, or fake passing tests.".to_string(),
            "Run real verification commands and attach zero-exit output evidence.".to_string(),
        ]
    });

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO pipeline_slices (
            id, run_id, seq, title, scope_kind, contract_markdown, allowed_globs_json,
            forbidden_globs_json, depends_on_json, guardrails_markdown, acceptance_criteria_json,
            design_options_json, required_reviews_json, status, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'draft_contract', ?14, ?14)",
        params![
            id,
            run_id,
            next_seq,
            title,
            scope_kind,
            req.contract_markdown.unwrap_or_default(),
            serde_json::to_string(&req.allowed_globs.unwrap_or_default())?,
            serde_json::to_string(&req.forbidden_globs.unwrap_or_default())?,
            serde_json::to_string(&req.depends_on.unwrap_or_default())?,
            serde_json::to_string(&guardrails)?,
            serde_json::to_string(&req.acceptance_criteria.unwrap_or_default())?,
            serde_json::to_string(&req.design_options.unwrap_or_default())?,
            serde_json::to_string(&required_reviews)?,
            now
        ],
    )?;
    conn.execute(
        "UPDATE pipeline_runs SET updated_at = ?1 WHERE id = ?2",
        params![now, run_id],
    )?;
    get_slice_dto(conn, &id)
}

pub fn update_slice(
    conn: &Connection,
    slice_id: &str,
    req: UpdatePipelineSliceRequest,
) -> WpResult<PipelineSliceDto> {
    let cur = get_slice_dto(conn, slice_id)?;
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(cur.title);
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices SET
            title = ?1,
            scope_kind = ?2,
            contract_markdown = ?3,
            allowed_globs_json = ?4,
            forbidden_globs_json = ?5,
            depends_on_json = ?6,
            guardrails_markdown = ?7,
            acceptance_criteria_json = ?8,
            design_options_json = ?9,
            implementer_client = ?10,
            implementer_model = ?11,
            implementer_session_id = ?12,
            updated_at = ?13
         WHERE id = ?14",
        params![
            title,
            req.scope_kind.unwrap_or(cur.scope_kind),
            req.contract_markdown.unwrap_or(cur.contract_markdown),
            serde_json::to_string(&req.allowed_globs.unwrap_or(cur.allowed_globs))?,
            serde_json::to_string(&req.forbidden_globs.unwrap_or(cur.forbidden_globs))?,
            serde_json::to_string(&req.depends_on.unwrap_or(cur.depends_on))?,
            serde_json::to_string(&req.guardrails.unwrap_or(cur.guardrails))?,
            serde_json::to_string(&req.acceptance_criteria.unwrap_or(cur.acceptance_criteria))?,
            serde_json::to_string(&req.design_options.unwrap_or(cur.design_options))?,
            req.implementer_client.or(cur.implementer_client),
            req.implementer_model.or(cur.implementer_model),
            req.implementer_session_id.or(cur.implementer_session_id),
            now,
            slice_id
        ],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn delete_slice(conn: &Connection, slice_id: &str) -> WpResult<()> {
    let affected = conn.execute("DELETE FROM pipeline_slices WHERE id = ?1", [slice_id])?;
    if affected == 0 {
        return Err(WpError::NotFound(format!(
            "Pipeline slice '{slice_id}' not found"
        )));
    }
    Ok(())
}

fn require_repo_root(run: &PipelineRunDto) -> WpResult<PathBuf> {
    let raw = run
        .project_local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            WpError::Validation("Linked project does not have a local repository path".to_string())
        })?;
    let p = PathBuf::from(raw);
    if !p.is_dir() || !p.join(".git").exists() {
        return Err(WpError::Git(format!(
            "Project path is not a Git repository: {}",
            p.display()
        )));
    }
    Ok(p)
}

pub fn commit_plan_to_base(conn: &Connection, slice_id: &str) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    let run = fetch_run_row(conn, &slice.run_id)?;
    let repo_root = require_repo_root(&run)?;

    let plan_rel = validate_safe_rel_path(&run.plan_doc_path)?;
    let plan_abs = repo_root.join(&plan_rel);
    if let Some(parent) = plan_abs.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let contract_rel = format!(
        ".workflow/contracts/s{:02}-{}.md",
        slice.seq,
        slugify(&slice.title, 32)
    );
    let contract_abs = repo_root.join(&contract_rel);
    if let Some(parent) = contract_abs.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let frontmatter = serde_json::json!({
        "slice_id": slice.id,
        "seq": slice.seq,
        "scope_kind": slice.scope_kind,
        "allowed_globs": slice.allowed_globs,
        "forbidden_globs": slice.forbidden_globs,
        "depends_on": slice.depends_on,
        "acceptance_criteria": slice.acceptance_criteria,
    });
    let contract_file_body = format!(
        "<!--\n{}\n-->\n\n{}\n",
        serde_json::to_string_pretty(&frontmatter)?,
        slice.dispatch_prompt
    );
    std::fs::write(&contract_abs, contract_file_body)?;

    let mut plan_doc = if plan_abs.is_file() {
        std::fs::read_to_string(&plan_abs)?
    } else {
        format!(
            "# Pipeline Plan: {}\n\n- Run ID: `{}`\n- Base Branch: `{}`\n\n## Slices\n",
            run.title, run.id, run.base_branch
        )
    };
    let marker = format!("<!-- wp-slice:{} -->", slice.id);
    if !plan_doc.contains(&marker) {
        plan_doc.push_str(&format!(
            "\n- {marker} **S{}**: {} (`{}` · `{}`)\n",
            slice.seq, slice.title, slice.scope_kind, contract_rel
        ));
    }
    std::fs::write(&plan_abs, plan_doc)?;

    let _ = run_git_bytes(&repo_root, &["checkout", &run.base_branch], None);
    let (ok_add, _, err_add) = run_git_bytes(&repo_root, &["add", &plan_rel, &contract_rel], None)?;
    if !ok_add {
        return Err(WpError::Git(format!(
            "Failed staging plan files: {err_add}"
        )));
    }
    let msg = format!(
        "docs(pipeline): commit plan & contract S{:02} - {}",
        slice.seq, slice.title
    );
    let (ok_diff, out_diff, _) =
        run_git_bytes(&repo_root, &["diff", "--cached", "--name-only"], None)?;
    if ok_diff && !String::from_utf8_lossy(&out_diff).trim().is_empty() {
        let (ok_c, _, err_c) = run_git_bytes(&repo_root, &["commit", "-m", &msg], None)?;
        if !ok_c {
            return Err(WpError::Git(format!(
                "Failed committing plan/contract to {}: {err_c}",
                run.base_branch
            )));
        }
    }

    let next_status = if slice.scope_kind == "design_mockup"
        || (!slice.design_options.is_empty() && slice.design_selected_option.is_empty())
    {
        "design_review"
    } else {
        "plan_committed"
    };
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![next_status, now, slice_id],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn record_design_decision(
    conn: &Connection,
    slice_id: &str,
    req: RecordDesignDecisionRequest,
) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    let selected = req.selected_option.trim().to_string();
    if selected.is_empty() {
        return Err(WpError::Validation(
            "selected_option cannot be empty".to_string(),
        ));
    }
    let note = req.decision_note.unwrap_or_default().trim().to_string();
    let now = Utc::now().to_rfc3339();
    let next_status = if slice.status == "draft_contract" || slice.status == "design_review" {
        "plan_committed"
    } else {
        slice.status.as_str()
    };
    conn.execute(
        "UPDATE pipeline_slices
         SET design_selected_option = ?1, design_decision_note = ?2, status = ?3, updated_at = ?4
         WHERE id = ?5",
        params![selected, note, next_status, now, slice_id],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn create_slice_worktree(
    conn: &Connection,
    slice_id: &str,
    req: CreateSliceWorktreeRequest,
) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    if matches!(slice.status.as_str(), "draft_contract" | "design_review") {
        return Err(WpError::Validation(
            "Commit slice plan/contract (and design decision if applicable) before creating an isolated worktree".to_string(),
        ));
    }

    let run = fetch_run_row(conn, &slice.run_id)?;
    if !slice.depends_on.is_empty() {
        let all_slices = load_slices_for_run(conn, &run)?;
        for dep_id in &slice.depends_on {
            if let Some(dep) = all_slices.iter().find(|x| &x.id == dep_id) {
                if dep.status != "merged_archived" {
                    return Err(WpError::Conflict(format!(
                        "Dependency slice S{} '{}' is not merged_archived yet (current status: {})",
                        dep.seq, dep.title, dep.status
                    )));
                }
            }
        }
    }

    let repo_root = require_repo_root(&run)?;
    let base_branch = match req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(b) => validate_git_ref_name(b, "base_branch")?,
        None => run.base_branch.clone(),
    };

    let run_short: String = run
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect();
    let branch_name = match req
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(b) => validate_git_ref_name(b, "branch_name")?,
        None => format!(
            "wp/pipe-{run_short}-s{:02}-{}",
            slice.seq,
            slugify(&slice.title, 20)
        ),
    };

    let wt_path = match req
        .worktree_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => {
            if custom.contains("..") {
                return Err(WpError::PathSafety(
                    "Worktree dir cannot contain '..'".to_string(),
                ));
            }
            PathBuf::from(custom)
        }
        None => {
            let parent = repo_root.parent().ok_or_else(|| {
                WpError::PathSafety("Cannot resolve parent directory of repo".to_string())
            })?;
            let repo_name = repo_root
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| slugify(s, 24))
                .unwrap_or_else(|| "repo".to_string());
            parent
                .join(".wp-worktrees")
                .join(format!("{repo_name}-{run_short}-s{:02}", slice.seq))
        }
    };

    if let Some(parent) = wt_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let wt_str = wt_path.to_string_lossy().into_owned();
    let (ok, _, err) = run_git_bytes(
        &repo_root,
        &["worktree", "add", "-b", &branch_name, &wt_str, &base_branch],
        None,
    )?;
    if !ok {
        return Err(WpError::Git(format!(
            "git worktree add failed for branch '{branch_name}': {err}"
        )));
    }

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices
         SET worktree_path = ?1, branch_name = ?2, status = 'in_worktree', updated_at = ?3
         WHERE id = ?4",
        params![wt_str, branch_name, now, slice_id],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn submit_slice_evidence(
    conn: &Connection,
    slice_id: &str,
    req: SubmitSliceEvidenceRequest,
) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    if !matches!(
        slice.status.as_str(),
        "in_worktree" | "rework" | "evidence_ready"
    ) {
        return Err(WpError::Validation(format!(
            "Cannot submit execution evidence while slice is in '{}'",
            slice.status
        )));
    }
    let cmd = req.command.trim().to_string();
    if cmd.is_empty() {
        return Err(WpError::Validation(
            "Verification command cannot be empty".to_string(),
        ));
    }
    if req.exit_code != 0 {
        return Err(WpError::Validation(format!(
            "Gate rejected non-zero verification exit_code={}. Fix failures before submitting for review.",
            req.exit_code
        )));
    }

    let run = fetch_run_row(conn, &slice.run_id)?;
    let wt_str = slice.worktree_path.as_deref().ok_or_else(|| {
        WpError::Validation("Slice does not have an isolated worktree".to_string())
    })?;
    let wt_path = Path::new(wt_str);
    if !wt_path.is_dir() {
        return Err(WpError::Git(format!(
            "Slice worktree directory is missing: {wt_str}"
        )));
    }

    let (ok_sha, out_sha, err_sha) =
        run_git_bytes(wt_path, &["rev-parse", "--verify", "HEAD"], None)?;
    if !ok_sha {
        return Err(WpError::Git(format!(
            "Failed reading worktree HEAD SHA: {err_sha}"
        )));
    }
    let head_sha = String::from_utf8_lossy(&out_sha).trim().to_string();

    // Run Layer 1 Zero-Token Deterministic Pre-Flight Gate
    let preflight = run_preflight_gate(
        wt_path,
        &run.base_branch,
        &slice.allowed_globs,
        &slice.forbidden_globs,
    )?;

    let has_secret_leak = preflight.checks.iter().any(|c| c.rule == "SECRET_LEAK");
    if has_secret_leak {
        return Err(WpError::Validation(
            "Layer 1 Gate HARD-BLOCKED: Potential secret or private key literal found in diff."
                .to_string(),
        ));
    }

    let waive = req
        .waive_preflight_reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !preflight.passed && waive.is_none() {
        let reasons: Vec<String> = preflight
            .checks
            .iter()
            .filter(|c| c.severity == "blocking")
            .map(|c| format!("[{}] {}", c.rule, c.detail))
            .collect();
        return Err(WpError::Validation(format!(
            "Layer 1 Zero-Token Pre-Flight Gate blocked transition to review: {}",
            reasons.join(" | ")
        )));
    }

    let mut evidence = slice.evidence;
    evidence.push(SliceEvidenceItemDto {
        command: cmd,
        exit_code: req.exit_code,
        output_excerpt: req.output_excerpt,
        recorded_at: Utc::now().to_rfc3339(),
    });

    let required_reviews = if slice.scope_kind == "hygiene" || slice.scope_kind == "design_mockup" {
        slice.required_reviews
    } else if !preflight.required_reviews.is_empty() {
        preflight.required_reviews.clone()
    } else {
        slice.required_reviews
    };

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices SET
            evidence_commands_json = ?1,
            evidence_commit_sha = ?2,
            preflight_report_json = ?3,
            required_reviews_json = ?4,
            implementer_client = COALESCE(?5, implementer_client),
            implementer_model = COALESCE(?6, implementer_model),
            implementer_session_id = COALESCE(?7, implementer_session_id),
            status = 'in_review',
            updated_at = ?8
         WHERE id = ?9",
        params![
            serde_json::to_string(&evidence)?,
            head_sha,
            serde_json::to_string(&preflight)?,
            serde_json::to_string(&required_reviews)?,
            req.implementer_client,
            req.implementer_model,
            req.implementer_session_id,
            now,
            slice_id
        ],
    )?;
    get_slice_dto(conn, slice_id)
}

struct NewReviewRecord<'a> {
    run_id: &'a str,
    slice_id: Option<&'a str>,
    review_kind: &'a str,
    role_key: &'a str,
    reviewer_client: &'a str,
    reviewer_mode: &'a str,
    reviewer_model: &'a str,
    reviewer_reasoning: &'a str,
    reviewer_session_id: Option<&'a str>,
    reviewed_commit_sha: Option<&'a str>,
    is_shadow: bool,
    same_family_warning: bool,
    verdict: &'a str,
    summary: &'a str,
    findings: &'a [PipelineFindingInput],
    raw_report_markdown: &'a str,
    duration_ms: i64,
}

fn insert_review_and_findings(
    conn: &Connection,
    rec: NewReviewRecord<'_>,
) -> WpResult<PipelineReviewDto> {
    let review_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO pipeline_reviews (
            id, run_id, slice_id, review_kind, role_key, reviewer_client, reviewer_mode,
            reviewer_model, reviewer_reasoning_effort, reviewer_session_id, reviewed_commit_sha,
            is_shadow, same_family_warning, verdict, summary, raw_output, duration_ms, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![
            review_id,
            rec.run_id,
            rec.slice_id,
            rec.review_kind,
            rec.role_key,
            rec.reviewer_client,
            rec.reviewer_mode,
            rec.reviewer_model,
            rec.reviewer_reasoning,
            rec.reviewer_session_id,
            rec.reviewed_commit_sha,
            i64::from(rec.is_shadow),
            i64::from(rec.same_family_warning),
            rec.verdict,
            rec.summary,
            rec.raw_report_markdown,
            rec.duration_ms,
            now
        ],
    )?;

    for f in rec.findings {
        let fid = Uuid::new_v4().to_string();
        let file_clean = f.file.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let grounded = if file_clean.is_some() && f.line.is_some_and(|l| l > 0) {
            "grounded"
        } else {
            "ungrounded"
        };
        conn.execute(
            "INSERT INTO pipeline_findings (
                id, review_id, slice_id, severity, category, file_path, line_start, line_end,
                title, detail, evidence_snippet, fix_hint, grounding_status, triage_status,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'raw', ?14, ?14)",
            params![
                fid,
                review_id,
                rec.slice_id,
                if f.severity.trim().is_empty() {
                    "medium"
                } else {
                    f.severity.trim()
                },
                if f.category.trim().is_empty() {
                    "logic"
                } else {
                    f.category.trim()
                },
                file_clean,
                f.line,
                f.line_end,
                f.summary.trim(),
                f.detail.as_deref().unwrap_or(f.summary.trim()),
                f.evidence_snippet.as_deref(),
                f.suggestion.as_deref(),
                grounded,
                now
            ],
        )?;
    }

    let where_clause = "id = ?1";
    load_reviews_where(conn, where_clause, &review_id)?
        .into_iter()
        .next()
        .ok_or_else(|| WpError::Database("Failed loading inserted review".into()))
}

pub fn submit_slice_review(
    conn: &Connection,
    slice_id: &str,
    req: SubmitSliceReviewRequest,
) -> WpResult<PipelineReviewDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    let is_shadow = req.is_shadow.unwrap_or(false);
    if !is_shadow
        && !matches!(
            slice.status.as_str(),
            "in_review" | "main_verify" | "rework"
        )
    {
        return Err(WpError::Validation(format!(
            "Cannot submit slice review while slice status is '{}'",
            slice.status
        )));
    }

    // Anti-Self-Review Hard Gate
    if let (Some(imp_sid), Some(rev_sid)) = (
        slice
            .implementer_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        req.reviewer_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        if imp_sid == rev_sid {
            return Err(WpError::Validation(
                "Anti-self-review gate: reviewer_session_id cannot match implementer_session_id; launch a fresh read-only review session".to_string(),
            ));
        }
    }

    let review_kind = req.review_kind.trim().to_string();
    let role_key = req.reviewer_role.clone().unwrap_or_else(|| {
        if review_kind == "frontend" || review_kind == "design" {
            "reviewer_frontend".to_string()
        } else {
            "reviewer_backend".to_string()
        }
    });
    let same_family_warning = match (
        slice.implementer_model.as_deref().and_then(model_family),
        model_family(&req.reviewer_model),
    ) {
        (Some(f1), Some(f2)) => f1 == f2,
        _ => false,
    };

    let commit_sha = req
        .reviewed_commit_sha
        .clone()
        .or_else(|| slice.evidence_commit_sha.clone());

    let verdict = req.verdict.trim().to_string();
    if !matches!(
        verdict.as_str(),
        "approved" | "changes_requested" | "audit_recorded"
    ) {
        return Err(WpError::Validation(format!(
            "Invalid review verdict '{verdict}'"
        )));
    }

    let rev = insert_review_and_findings(
        conn,
        NewReviewRecord {
            run_id: &slice.run_id,
            slice_id: Some(slice_id),
            review_kind: &review_kind,
            role_key: &role_key,
            reviewer_client: req.reviewer_client.trim(),
            reviewer_mode: "cli_readonly",
            reviewer_model: req.reviewer_model.trim(),
            reviewer_reasoning: req.reviewer_reasoning.as_deref().unwrap_or("high"),
            reviewer_session_id: req.reviewer_session_id.as_deref(),
            reviewed_commit_sha: commit_sha.as_deref(),
            is_shadow,
            same_family_warning,
            verdict: &verdict,
            summary: req.summary.as_deref().unwrap_or(""),
            findings: &req.findings,
            raw_report_markdown: &req.raw_report_markdown,
            duration_ms: req.duration_ms.unwrap_or(0),
        },
    )?;

    if !is_shadow {
        let now = Utc::now().to_rfc3339();
        if verdict == "changes_requested" {
            conn.execute(
                "UPDATE pipeline_slices
                 SET status = 'rework', rework_count = rework_count + 1, updated_at = ?1
                 WHERE id = ?2",
                params![now, slice_id],
            )?;
        } else if verdict == "approved" {
            // Re-evaluate whether ALL required_reviews have primary approved reviews at current evidence_commit_sha
            let updated = get_slice_dto(conn, slice_id)?;
            let target_sha = updated.evidence_commit_sha.as_deref().unwrap_or("");
            let all_approved = updated.required_reviews.iter().all(|req_kind| {
                updated
                    .reviews
                    .iter()
                    .rev()
                    .find(|r| !r.is_shadow && &r.review_kind == req_kind)
                    .is_some_and(|latest| {
                        latest.verdict == "approved"
                            && (target_sha.is_empty()
                                || latest.reviewed_commit_sha.as_deref() == Some(target_sha))
                    })
            });
            if all_approved {
                conn.execute(
                    "UPDATE pipeline_slices SET status = 'main_verify', updated_at = ?1 WHERE id = ?2",
                    params![now, slice_id],
                )?;
            }
        }
    }

    Ok(rev)
}

pub fn request_slice_rework(
    conn: &Connection,
    slice_id: &str,
    _req: RequestSliceReworkRequest,
) -> WpResult<PipelineSliceDto> {
    let _ = get_slice_dto(conn, slice_id)?;
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices SET status = 'rework', rework_count = rework_count + 1, updated_at = ?1 WHERE id = ?2",
        params![now, slice_id],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn preview_merge_dry_run(conn: &Connection, slice_id: &str) -> WpResult<MergeDryRunDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    let run = fetch_run_row(conn, &slice.run_id)?;
    let repo_root = require_repo_root(&run)?;
    let slice_branch = slice.temp_branch.as_deref().ok_or_else(|| {
        WpError::Validation("Slice has no temporary branch for merge dry-run".to_string())
    })?;

    let (ok, stdout, stderr) = run_git_bytes(
        &repo_root,
        &["merge-tree", "--write-tree", &run.base_branch, slice_branch],
        None,
    )?;
    let out_str = String::from_utf8_lossy(&stdout);
    let mut conflict_files = Vec::new();
    if !ok {
        for line in out_str.lines() {
            if let Some(rest) = line.strip_prefix("CONFLICT ") {
                conflict_files.push(rest.trim().to_string());
            }
        }
    }
    Ok(MergeDryRunDto {
        clean: ok,
        base_branch: run.base_branch,
        slice_branch: slice_branch.to_string(),
        conflict_files,
        summary: if ok {
            "0 merge conflicts detected by in-memory git merge-tree dry-run.".to_string()
        } else {
            format!("Merge conflict detected: {} {stderr}", out_str.trim())
        },
    })
}

pub fn submit_main_verify(
    conn: &Connection,
    slice_id: &str,
    req: SubmitMainVerifyRequest,
) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    if slice.status != "main_verify" {
        return Err(WpError::Validation(format!(
            "Slice must pass independent reviews into 'main_verify' before final verification (current: '{}')",
            slice.status
        )));
    }
    if req.command.trim().is_empty() || req.exit_code != 0 {
        return Err(WpError::Validation(
            "Final orchestrator verification must run real commands and pass with exit_code=0"
                .to_string(),
        ));
    }
    let touches_ui = slice
        .required_reviews
        .iter()
        .any(|r| r == "frontend" || r == "design");
    let ui_verified = req.ui_verified.unwrap_or(false);
    if touches_ui && !ui_verified {
        return Err(WpError::Validation(
            "UI/visual slices require confirming target runtime / simulator verification (ui_verified=true)".to_string(),
        ));
    }
    let mv = SliceMainVerifyDto {
        command: req.command.trim().to_string(),
        exit_code: req.exit_code,
        output_excerpt: req.output_excerpt,
        ui_verified,
        recorded_at: Utc::now().to_rfc3339(),
    };
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices
         SET main_verify_commands_json = ?1, runtime_smoke_confirmed = ?2, updated_at = ?3
         WHERE id = ?4",
        params![
            serde_json::to_string(&vec![mv])?,
            i64::from(ui_verified),
            now,
            slice_id
        ],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn merge_and_archive_slice(
    conn: &Connection,
    slice_id: &str,
    req: MergeArchiveSliceRequest,
) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    if slice.status != "main_verify" {
        return Err(WpError::Validation(format!(
            "Slice must be in 'main_verify' to merge & archive (current: '{}')",
            slice.status
        )));
    }
    let Some(ref mv) = slice.main_verify else {
        return Err(WpError::Validation(
            "Final orchestrator verification (main_verify) has not been recorded yet".to_string(),
        ));
    };
    if mv.exit_code != 0 {
        return Err(WpError::Validation(
            "main_verify did not pass (exit_code != 0)".to_string(),
        ));
    }

    // Verify Anti-TOCTOU commit SHA consistency on worktree
    let wt_str = slice
        .worktree_path
        .as_deref()
        .ok_or_else(|| WpError::Validation("Missing worktree_path".to_string()))?;
    let wt_path = Path::new(wt_str);
    let (ok_sha, out_sha, _) = run_git_bytes(wt_path, &["rev-parse", "--verify", "HEAD"], None)?;
    if !ok_sha {
        return Err(WpError::Git(
            "Failed reading current worktree HEAD before merge".to_string(),
        ));
    }
    let current_head = String::from_utf8_lossy(&out_sha).trim().to_string();
    if slice.evidence_commit_sha.as_deref() != Some(current_head.as_str()) {
        return Err(WpError::Validation(format!(
            "Anti-TOCTOU gate: worktree HEAD ({current_head}) changed after last reviewed commit ({:?}); re-submit evidence & reviews",
            slice.evidence_commit_sha
        )));
    }

    // Re-check all required reviews are approved on current HEAD
    for req_kind in &slice.required_reviews {
        let latest = slice
            .reviews
            .iter()
            .rev()
            .find(|r| !r.is_shadow && &r.review_kind == req_kind);
        let ok = latest.is_some_and(|r| {
            r.verdict == "approved"
                && r.reviewed_commit_sha.as_deref() == Some(current_head.as_str())
        });
        if !ok {
            return Err(WpError::Validation(format!(
                "Missing current approved '{req_kind}' review matching commit {current_head}"
            )));
        }
    }

    let run = fetch_run_row(conn, &slice.run_id)?;
    let repo_root = require_repo_root(&run)?;
    let slice_branch = slice
        .temp_branch
        .as_deref()
        .ok_or_else(|| WpError::Validation("Slice missing temp_branch".to_string()))?;

    let (ok_st, out_st, _) = run_git_bytes(&repo_root, &["status", "--porcelain"], None)?;
    if ok_st && !String::from_utf8_lossy(&out_st).trim().is_empty() {
        return Err(WpError::Conflict(format!(
            "Base repository '{}' has uncommitted changes; commit or stash before --no-ff merge",
            repo_root.display()
        )));
    }

    let (ok_co, _, err_co) = run_git_bytes(&repo_root, &["checkout", &run.base_branch], None)?;
    if !ok_co {
        return Err(WpError::Git(format!(
            "Failed checking out {}: {err_co}",
            run.base_branch
        )));
    }

    let merge_msg = format!(
        "feat(pipeline): merge slice S{:02} - {} [no-ff]",
        slice.seq, slice.title
    );
    let (ok_merge, _, err_merge) = run_git_bytes(
        &repo_root,
        &["merge", "--no-ff", "-m", &merge_msg, slice_branch],
        None,
    )?;
    if !ok_merge {
        let _ = run_git_bytes(&repo_root, &["merge", "--abort"], None);
        return Err(WpError::Git(format!(
            "git merge --no-ff failed: {err_merge}"
        )));
    }

    let (_, merge_out, _) = run_git_bytes(&repo_root, &["rev-parse", "--verify", "HEAD"], None)?;
    let merge_sha = String::from_utf8_lossy(&merge_out).trim().to_string();

    let run_short: String = run
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect();
    let archive_tag = match req
        .archive_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => validate_git_ref_name(custom, "archive_ref")?,
        None => format!("archive/{run_short}-s{:02}", slice.seq),
    };
    let (ok_tag, _, err_tag) =
        run_git_bytes(&repo_root, &["tag", "-f", &archive_tag, &merge_sha], None)?;
    if !ok_tag {
        return Err(WpError::Git(format!(
            "Failed creating immutable archive tag '{archive_tag}': {err_tag}"
        )));
    }

    if req.cleanup_worktree.unwrap_or(true) {
        let _ = run_git_bytes(&repo_root, &["worktree", "remove", "--force", wt_str], None);
        let _ = run_git_bytes(&repo_root, &["branch", "-d", slice_branch], None);
    }

    // Update plan doc with review & landing audit trail
    if let Ok(plan_rel) = validate_safe_rel_path(&run.plan_doc_path) {
        let plan_abs = repo_root.join(&plan_rel);
        if let Some(parent) = plan_abs.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut doc = std::fs::read_to_string(&plan_abs).unwrap_or_default();
        doc.push_str(&format!(
            "\n  - Merged S{:02}: `{}` -> `{}` (archive tag `{}`, main_verify=`{}`)\n",
            slice.seq, slice.title, merge_sha, archive_tag, mv.command
        ));
        if std::fs::write(&plan_abs, doc).is_ok() {
            let _ = run_git_bytes(&repo_root, &["add", &plan_rel], None);
            let _ = run_git_bytes(
                &repo_root,
                &[
                    "commit",
                    "-m",
                    &format!("docs(pipeline): record landing S{:02}", slice.seq),
                ],
                None,
            );
        }
    }

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices
         SET status = 'merged_archived', merge_commit_sha = ?1, archive_ref = ?2, updated_at = ?3
         WHERE id = ?4",
        params![merge_sha, archive_tag, now, slice_id],
    )?;
    conn.execute(
        "UPDATE pipeline_runs
         SET completed_slices_since_audit = completed_slices_since_audit + 1, updated_at = ?1
         WHERE id = ?2",
        params![now, run.id],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn revert_merged_slice(conn: &Connection, slice_id: &str) -> WpResult<PipelineSliceDto> {
    let slice = get_slice_dto(conn, slice_id)?;
    let merge_sha = slice.merge_commit_sha.as_deref().ok_or_else(|| {
        WpError::Validation("Slice has no merge_commit_sha to revert".to_string())
    })?;
    let run = fetch_run_row(conn, &slice.run_id)?;
    let repo_root = require_repo_root(&run)?;
    let (ok_st, out_st, _) = run_git_bytes(&repo_root, &["status", "--porcelain"], None)?;
    if ok_st && !String::from_utf8_lossy(&out_st).trim().is_empty() {
        return Err(WpError::Conflict(
            "Base branch must be clean before reverting merge commit".to_string(),
        ));
    }
    let _ = run_git_bytes(&repo_root, &["checkout", &run.base_branch], None);
    let (ok_rev, _, err_rev) = run_git_bytes(
        &repo_root,
        &["revert", "-m", "1", "--no-edit", merge_sha],
        None,
    )?;
    if !ok_rev {
        let _ = run_git_bytes(&repo_root, &["revert", "--abort"], None);
        return Err(WpError::Git(format!("git revert -m 1 failed: {err_rev}")));
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE pipeline_slices SET status = 'rework', rework_count = rework_count + 1, updated_at = ?1 WHERE id = ?2",
        params![now, slice_id],
    )?;
    get_slice_dto(conn, slice_id)
}

pub fn submit_run_audit(
    conn: &Connection,
    run_id: &str,
    req: SubmitRunAuditRequest,
) -> WpResult<PipelineReviewDto> {
    let _ = fetch_run_row(conn, run_id)?;
    insert_review_and_findings(
        conn,
        NewReviewRecord {
            run_id,
            slice_id: None,
            review_kind: req.review_kind.trim(),
            role_key: "auditor_hygiene",
            reviewer_client: req.reviewer_client.trim(),
            reviewer_mode: "cli_readonly",
            reviewer_model: req.reviewer_model.trim(),
            reviewer_reasoning: req.reviewer_reasoning.as_deref().unwrap_or("max"),
            reviewer_session_id: req.reviewer_session_id.as_deref(),
            reviewed_commit_sha: None,
            is_shadow: false,
            same_family_warning: false,
            verdict: "audit_recorded",
            summary: req.summary.as_deref().unwrap_or(""),
            findings: &req.findings,
            raw_report_markdown: &req.raw_report_markdown,
            duration_ms: 0,
        },
    )
}

pub fn triage_audit_review(
    conn: &Connection,
    review_id: &str,
    req: TriageReviewRequest,
) -> WpResult<PipelineReviewDto> {
    let now = Utc::now().to_rfc3339();
    for upd in &req.updates {
        let st = upd.status.trim();
        if !matches!(st, "raw" | "verified_true" | "false_positive" | "fixed") {
            return Err(WpError::Validation(format!(
                "Invalid finding triage status '{st}'"
            )));
        }
        conn.execute(
            "UPDATE pipeline_findings
             SET triage_status = ?1, triage_note = ?2, verified_by_session_id = ?3, updated_at = ?4
             WHERE id = ?5 AND review_id = ?6",
            params![
                st,
                upd.triage_note.as_deref(),
                upd.verified_by_session_id.as_deref(),
                now,
                upd.finding_id,
                review_id
            ],
        )?;
    }
    load_reviews_where(conn, "id = ?1", review_id)?
        .into_iter()
        .next()
        .ok_or_else(|| WpError::NotFound(format!("Pipeline review '{review_id}' not found")))
}

pub fn spawn_cleanup_slice(
    conn: &Connection,
    review_id: &str,
    req: SpawnCleanupSliceRequest,
) -> WpResult<PipelineSliceDto> {
    let rev = load_reviews_where(conn, "id = ?1", review_id)?
        .into_iter()
        .next()
        .ok_or_else(|| WpError::NotFound(format!("Pipeline review '{review_id}' not found")))?;

    let chosen_ids: Option<HashSet<String>> = req
        .finding_ids
        .as_ref()
        .filter(|v| !v.is_empty())
        .map(|v| v.iter().cloned().collect());

    let verified: Vec<&PipelineFindingDto> = rev
        .findings
        .iter()
        .filter(|f| {
            f.status == "verified_true" && chosen_ids.as_ref().is_none_or(|set| set.contains(&f.id))
        })
        .collect();
    if verified.is_empty() {
        return Err(WpError::Validation(
            "No 'verified_true' findings available to spawn cleanup slice; run triage first"
                .to_string(),
        ));
    }

    let mut globs = BTreeSet::new();
    let mut bullets = Vec::new();
    for f in &verified {
        if let Some(ref file) = f.file {
            globs.insert(file.clone());
        }
        bullets.push(format!(
            "- [{}] `{}:{}` — {} ({})",
            f.severity,
            f.file.as_deref().unwrap_or("*"),
            f.line.unwrap_or(0),
            f.summary,
            f.triage_note.as_deref().unwrap_or(f.fix_hint_display())
        ));
    }

    let slice = create_slice(
        conn,
        &rev.run_id,
        CreatePipelineSliceRequest {
            title: req.title.unwrap_or_else(|| format!("Hygiene Cleanup ({})", rev.review_kind)),
            scope_kind: Some("hygiene".to_string()),
            contract_markdown: Some(format!(
                "Clean up verified audit findings from `{review_id}`:\n\n{}",
                bullets.join("\n")
            )),
            allowed_globs: Some(globs.into_iter().collect()),
            forbidden_globs: None,
            depends_on: None,
            guardrails: Some(vec![
                "Only remove dead code / duplicates verified by triage; keep public behavior 100% intact.".to_string(),
            ]),
            acceptance_criteria: Some(vec![
                "Zero compiler warnings and full existing tests remain green.".to_string(),
            ]),
            design_options: None,
            require_design_review: Some(false),
        },
    )?;

    let now = Utc::now().to_rfc3339();
    for f in &verified {
        conn.execute(
            "UPDATE pipeline_findings SET spawned_slice_id = ?1, updated_at = ?2 WHERE id = ?3",
            params![slice.id, now, f.id],
        )?;
    }
    conn.execute(
        "UPDATE pipeline_runs SET completed_slices_since_audit = 0, updated_at = ?1 WHERE id = ?2",
        params![now, rev.run_id],
    )?;

    get_slice_dto(conn, &slice.id)
}

pub fn find_candidate_worktree_sessions(
    conn: &Connection,
    slice_id: &str,
) -> WpResult<Vec<WorktreeSessionCandidateDto>> {
    let slice = get_slice_dto(conn, slice_id)?;
    let Some(ref wt_path) = slice.worktree_path else {
        return Ok(Vec::new());
    };
    let target_key = normalize_path_key(wt_path);
    let mut stmt = conn.prepare(
        "SELECT external_session_id, client, title, primary_model, session_updated_at, workspace_path
         FROM sessions
         WHERE workspace_path IS NOT NULL AND workspace_path != ''
         ORDER BY COALESCE(session_updated_at, indexed_at) DESC
         LIMIT 200",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row_res in rows {
        let (sid, client, title, model, updated_at, ws) = row_res?;
        if normalize_path_key(&ws) == target_key {
            out.push(WorktreeSessionCandidateDto {
                session_id: sid,
                client,
                title,
                primary_model: model,
                updated_at,
                workspace_path: ws,
            });
            if out.len() >= 12 {
                break;
            }
        }
    }
    Ok(out)
}

pub fn get_guardrail_template(client: &str) -> WpResult<GuardrailTemplateDto> {
    let clean = client.trim().to_ascii_lowercase();
    let (file_name, heading) = match clean.as_str() {
        "antigravity" => (
            "GEMINI.md",
            "Antigravity Orchestrator / Read-Only Reviewer Contract",
        ),
        "codex" => (
            "AGENTS.md",
            "Codex CLI Isolated Worktree & Ephemeral Review Contract",
        ),
        "claude" => (
            "CLAUDE.md",
            "Claude Code Worktree & Plan-Mode Read-Only Contract",
        ),
        "t3" => (
            "T3_INSTRUCTIONS.md",
            "T3 Non-MCP Web Client Self-Contained Slice Contract",
        ),
        other => {
            return Err(WpError::Validation(format!(
                "Unsupported client template '{other}'"
            )));
        }
    };
    let mcp_note = if clean == "t3" {
        "Paste the exported self-contained slice contract from Work Flow Pipeline UI, and return a fenced `json` findings array so Work Flow can parse your review cleanly."
    } else {
        "Use Work Flow MCP tools (`pipeline_get_routing`, `pipeline_get_contract`, `pipeline_submit_evidence`, `pipeline_submit_review`, `pipeline_record_decision`) directly instead of relying on long chat memory."
    };
    let markdown = format!(
        "## {heading}

- **Strictly Read-Only Review/Audit**: Reviewers (`reviewer_frontend`, `reviewer_backend`, `auditor_hygiene`, `verifier_triage`) MUST execute in fresh read-only sessions and NEVER modify source files or run Git mutations.
- **Controlled Git Boundary**: Only Work Flow desktop invokes `git worktree add`, `merge --no-ff`, `archive/...` tags, and cleanup on explicit user confirmation.
- **Real Execution Evidence Required**: Never self-certify; attach exact commands, `exit_code = 0`, and worktree `HEAD` SHA.
- **Grounded Findings Only**: Cite exact `file_path:line_start`, severity, category, and actionable fix hint for every review finding.
- **Multi-Client Sync**: {mcp_note}
"
    );
    Ok(GuardrailTemplateDto {
        client: clean,
        file_name: file_name.to_string(),
        markdown,
    })
}

pub fn build_mcp_routing_snapshot(conn: &Connection) -> WpResult<serde_json::Value> {
    let roles = list_role_profiles(conn)?;
    let runs = list_runs(conn, None)?;
    Ok(serde_json::json!({
        "roles": roles,
        "active_runs": runs.into_iter().filter(|r| r.status == "active").collect::<Vec<_>>(),
    }))
}

pub fn build_mcp_contract_snapshot(
    conn: &Connection,
    slice_id: &str,
) -> WpResult<serde_json::Value> {
    let slice = get_slice_dto(conn, slice_id)?;
    let run = fetch_run_row(conn, &slice.run_id)?;
    let roles = list_role_profiles(conn)?;
    Ok(serde_json::json!({
        "run": run,
        "slice": slice,
        "roles": roles,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use crate::dto::common::ProjectStatus;
    use crate::dto::projects::CreateProjectRequest;
    use crate::projects::create_project;
    use tempfile::TempDir;

    fn git(repo: &Path, args: &[&str]) -> String {
        let (ok, out, err) = run_git_bytes(repo, args, None).unwrap();
        assert!(ok, "git {:?} failed: {err}", args);
        String::from_utf8_lossy(&out).trim().to_string()
    }

    #[test]
    fn full_12_step_git_worktree_hard_gated_pipeline_closed_loop() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let repo_dir = tmp.path().join("demo-repo");
        std::fs::create_dir_all(repo_dir.join("src")).unwrap();
        std::fs::create_dir_all(repo_dir.join("web").join("src")).unwrap();
        std::fs::write(
            repo_dir.join("src").join("lib.rs"),
            "pub fn v() -> i32 { 1 }\n",
        )
        .unwrap();
        std::fs::write(
            repo_dir.join("web").join("src").join("App.tsx"),
            "export const A = () => <div/>;\n",
        )
        .unwrap();

        git(&repo_dir, &["init", "-b", "main"]);
        git(&repo_dir, &["config", "user.name", "Pipeline Test"]);
        git(&repo_dir, &["config", "user.email", "test@workflow.local"]);
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-m", "init"]);

        let conn = open_connection(&data_root.join("hub.db")).unwrap();
        let proj = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "demo-repo".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: Some(repo_dir.to_string_lossy().into_owned()),
                quick_commands: vec![],
            },
        )
        .unwrap();

        // 1. Create Run + Design Mockup Slice + Parallel Feature Slice
        let detail = create_run(
            &conn,
            7,
            CreatePipelineRunRequest {
                project_id: proj.id.clone(),
                title: "Pipeline E2E".to_string(),
                tier: Some("flagship".to_string()),
                base_branch: Some("main".to_string()),
                audit_cadence: Some(1),
                plan_doc_path: None,
            },
        )
        .unwrap();

        let s1 = create_slice(
            &conn,
            &detail.run.id,
            CreatePipelineSliceRequest {
                title: "UI + Backend Feature".to_string(),
                scope_kind: Some("fullstack".to_string()),
                contract_markdown: Some("Implement feature & UI cleanly".to_string()),
                allowed_globs: Some(vec!["src/**".to_string(), "web/src/**".to_string()]),
                forbidden_globs: Some(vec![".github/**".to_string()]),
                depends_on: None,
                guardrails: None,
                acceptance_criteria: Some(vec!["All tests pass".to_string()]),
                design_options: Some(vec![
                    SliceDesignOptionDto {
                        id: "opt-a".to_string(),
                        label: "Clean Bento".to_string(),
                        preview_path: None,
                        summary: "Selected layout".to_string(),
                    },
                    SliceDesignOptionDto {
                        id: "opt-b".to_string(),
                        label: "Compact Rail".to_string(),
                        preview_path: None,
                        summary: "Alt".to_string(),
                    },
                ]),
                require_design_review: Some(true),
            },
        )
        .unwrap();

        let s2 = create_slice(
            &conn,
            &detail.run.id,
            CreatePipelineSliceRequest {
                title: "Overlapping Concurrent UI Slice".to_string(),
                scope_kind: Some("frontend".to_string()),
                contract_markdown: Some("Touch UI".to_string()),
                allowed_globs: Some(vec!["web/src/**".to_string()]),
                forbidden_globs: None,
                depends_on: Some(vec![s1.id.clone()]),
                guardrails: None,
                acceptance_criteria: None,
                design_options: None,
                require_design_review: None,
            },
        )
        .unwrap();
        assert!(!s2.conflict_overlaps.is_empty());

        // 2. Commit plan -> enters design_review; select mockup option -> plan_committed
        let s1 = commit_plan_to_base(&conn, &s1.id).unwrap();
        assert_eq!(s1.status, "design_review");
        assert!(create_slice_worktree(&conn, &s1.id, Default::default()).is_err());
        let s1 = record_design_decision(
            &conn,
            &s1.id,
            RecordDesignDecisionRequest {
                selected_option: "opt-a".to_string(),
                decision_note: Some("Best contrast".to_string()),
            },
        )
        .unwrap();
        assert_eq!(s1.status, "plan_committed");

        // Dependency gate rejects creating s2 before s1 merges
        let _ = commit_plan_to_base(&conn, &s2.id).unwrap();
        assert!(create_slice_worktree(&conn, &s2.id, Default::default()).is_err());

        // 3. Create isolated worktree for S1
        let s1 = create_slice_worktree(&conn, &s1.id, Default::default()).unwrap();
        assert_eq!(s1.status, "in_worktree");
        let wt = PathBuf::from(s1.worktree_path.as_ref().unwrap());
        assert!(wt.is_dir());

        // 4. Reject non-zero verification exit code
        assert!(submit_slice_evidence(
            &conn,
            &s1.id,
            SubmitSliceEvidenceRequest {
                command: "cargo test".to_string(),
                exit_code: 1,
                output_excerpt: "FAIL".to_string(),
                implementer_client: Some("ecpa_api".to_string()),
                implementer_model: Some("gemini-test".to_string()),
                implementer_session_id: Some("imp-thread-1".to_string()),
                waive_preflight_reason: None,
            }
        )
        .is_err());

        // 5. Layer 1 rejects E07 backdrop-blur
        std::fs::write(
            wt.join("web").join("src").join("App.tsx"),
            "export const A = () => <div className='backdrop-blur-md'/>;\n",
        )
        .unwrap();
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-m", "bad blur"]);
        assert!(submit_slice_evidence(
            &conn,
            &s1.id,
            SubmitSliceEvidenceRequest {
                command: "pnpm build".to_string(),
                exit_code: 0,
                output_excerpt: "ok".to_string(),
                implementer_client: Some("ecpa_api".to_string()),
                implementer_model: Some("gemini-test".to_string()),
                implementer_session_id: Some("imp-thread-1".to_string()),
                waive_preflight_reason: None,
            }
        )
        .is_err());

        // Fix backdrop-blur + change backend too
        std::fs::write(
            wt.join("web").join("src").join("App.tsx"),
            "export const A = () => <div className='bg-white'/>;\n",
        )
        .unwrap();
        std::fs::write(wt.join("src").join("lib.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-m", "clean ui + backend"]);

        let s1 = submit_slice_evidence(
            &conn,
            &s1.id,
            SubmitSliceEvidenceRequest {
                command: "cargo test && pnpm build".to_string(),
                exit_code: 0,
                output_excerpt: "all green".to_string(),
                implementer_client: Some("ecpa_api".to_string()),
                implementer_model: Some("gemini-test".to_string()),
                implementer_session_id: Some("imp-thread-1".to_string()),
                waive_preflight_reason: None,
            },
        )
        .unwrap();
        assert_eq!(s1.status, "in_review");
        assert_eq!(s1.required_reviews, vec!["frontend", "backend"]);

        // 6. Anti-Self-Review Hard Gate rejects implementer's session id
        assert!(submit_slice_review(
            &conn,
            &s1.id,
            SubmitSliceReviewRequest {
                review_kind: "backend".to_string(),
                reviewer_role: None,
                reviewer_client: "codex".to_string(),
                reviewer_model: "gpt-test".to_string(),
                reviewer_reasoning: Some("max".to_string()),
                reviewer_session_id: Some("imp-thread-1".to_string()),
                reviewed_commit_sha: s1.evidence_commit_sha.clone(),
                is_shadow: None,
                verdict: "approved".to_string(),
                summary: None,
                findings: vec![],
                raw_report_markdown: "LGTM".to_string(),
                duration_ms: None,
            }
        )
        .is_err());

        // 7. Backend changes_requested moves to rework; frontend shadow review doesn't block
        submit_slice_review(
            &conn,
            &s1.id,
            SubmitSliceReviewRequest {
                review_kind: "backend".to_string(),
                reviewer_role: None,
                reviewer_client: "codex".to_string(),
                reviewer_model: "gpt-test".to_string(),
                reviewer_reasoning: Some("max".to_string()),
                reviewer_session_id: Some("rev-be-1".to_string()),
                reviewed_commit_sha: s1.evidence_commit_sha.clone(),
                is_shadow: Some(false),
                verdict: "changes_requested".to_string(),
                summary: Some("Add unit test".to_string()),
                findings: vec![PipelineFindingInput {
                    severity: "high".to_string(),
                    category: "testing".to_string(),
                    file: Some("src/lib.rs".to_string()),
                    line: Some(1),
                    line_end: Some(1),
                    summary: "Missing test".to_string(),
                    detail: None,
                    evidence_snippet: None,
                    suggestion: Some("Add test_v".to_string()),
                }],
                raw_report_markdown: "Fix test".to_string(),
                duration_ms: Some(1200),
            },
        )
        .unwrap();
        let s1_rework = get_slice_dto(&conn, &s1.id).unwrap();
        assert_eq!(s1_rework.status, "rework");
        assert_eq!(s1_rework.rework_round, 1);
        assert_eq!(
            s1_rework.implementer_session_id.as_deref(),
            Some("imp-thread-1")
        );

        // Fix in worktree & re-submit evidence on SAME implementer session
        std::fs::write(wt.join("src").join("lib.rs"), "pub fn v() -> i32 { 42 }\n").unwrap();
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-m", "fix rework"]);
        let s1 = submit_slice_evidence(
            &conn,
            &s1.id,
            SubmitSliceEvidenceRequest {
                command: "cargo test".to_string(),
                exit_code: 0,
                output_excerpt: "ok".to_string(),
                implementer_client: Some("ecpa_api".to_string()),
                implementer_model: Some("gemini-test".to_string()),
                implementer_session_id: Some("imp-thread-1".to_string()),
                waive_preflight_reason: None,
            },
        )
        .unwrap();

        // Shadow review doesn't satisfy primary approval
        let shadow = submit_slice_review(
            &conn,
            &s1.id,
            SubmitSliceReviewRequest {
                review_kind: "frontend".to_string(),
                reviewer_role: None,
                reviewer_client: "codex".to_string(),
                reviewer_model: "shadow-model".to_string(),
                reviewer_reasoning: None,
                reviewer_session_id: Some("rev-shadow-1".to_string()),
                reviewed_commit_sha: s1.evidence_commit_sha.clone(),
                is_shadow: Some(true),
                verdict: "approved".to_string(),
                summary: None,
                findings: vec![],
                raw_report_markdown: "shadow ok".to_string(),
                duration_ms: None,
            },
        )
        .unwrap();
        assert!(shadow.is_shadow);
        assert_eq!(get_slice_dto(&conn, &s1.id).unwrap().status, "in_review");

        // Fresh dual approval moves to main_verify
        submit_slice_review(
            &conn,
            &s1.id,
            SubmitSliceReviewRequest {
                review_kind: "frontend".to_string(),
                reviewer_role: None,
                reviewer_client: "claude".to_string(),
                reviewer_model: "claude-test".to_string(),
                reviewer_reasoning: Some("high".to_string()),
                reviewer_session_id: Some("rev-fe-2".to_string()),
                reviewed_commit_sha: s1.evidence_commit_sha.clone(),
                is_shadow: Some(false),
                verdict: "approved".to_string(),
                summary: Some("UI LGTM".to_string()),
                findings: vec![],
                raw_report_markdown: "UI LGTM".to_string(),
                duration_ms: None,
            },
        )
        .unwrap();
        submit_slice_review(
            &conn,
            &s1.id,
            SubmitSliceReviewRequest {
                review_kind: "backend".to_string(),
                reviewer_role: None,
                reviewer_client: "codex".to_string(),
                reviewer_model: "gpt-test".to_string(),
                reviewer_reasoning: Some("max".to_string()),
                reviewer_session_id: Some("rev-be-2".to_string()),
                reviewed_commit_sha: s1.evidence_commit_sha.clone(),
                is_shadow: Some(false),
                verdict: "approved".to_string(),
                summary: Some("BE LGTM".to_string()),
                findings: vec![],
                raw_report_markdown: "BE LGTM".to_string(),
                duration_ms: None,
            },
        )
        .unwrap();
        assert_eq!(get_slice_dto(&conn, &s1.id).unwrap().status, "main_verify");

        // 8. Merge dry-run + final verify + controlled --no-ff merge & archive
        let dry = preview_merge_dry_run(&conn, &s1.id).unwrap();
        assert!(dry.clean);
        assert!(submit_main_verify(
            &conn,
            &s1.id,
            SubmitMainVerifyRequest {
                command: "cargo test".to_string(),
                exit_code: 0,
                output_excerpt: "ok".to_string(),
                ui_verified: Some(false), // Must reject UI slice without runtime confirmation
            }
        )
        .is_err());

        submit_main_verify(
            &conn,
            &s1.id,
            SubmitMainVerifyRequest {
                command: "cargo test && pnpm build".to_string(),
                exit_code: 0,
                output_excerpt: "all passed".to_string(),
                ui_verified: Some(true),
            },
        )
        .unwrap();

        let merged =
            merge_and_archive_slice(&conn, &s1.id, MergeArchiveSliceRequest::default()).unwrap();
        assert_eq!(merged.status, "merged_archived");
        assert!(merged.merge_commit_sha.is_some());
        assert!(merged
            .archive_ref
            .as_deref()
            .unwrap()
            .starts_with("archive/"));
        assert!(!wt.exists());
        let tags = git(&repo_dir, &["tag"]);
        assert!(tags.contains(merged.archive_ref.as_deref().unwrap()));

        // 9. Audit due triggered after 1 merged slice -> Periodic Hygiene Audit + Triage -> Spawn cleanup
        let post_run = get_run_detail(&conn, &detail.run.id).unwrap();
        assert!(post_run.run.audit_due);

        let audit = submit_run_audit(
            &conn,
            &detail.run.id,
            SubmitRunAuditRequest {
                review_kind: "global_hygiene".to_string(),
                reviewer_client: "codex".to_string(),
                reviewer_model: "gpt-test".to_string(),
                reviewer_reasoning: Some("max".to_string()),
                reviewer_session_id: Some("aud-1".to_string()),
                summary: Some("Found 1 real dead fn and 1 false positive".to_string()),
                findings: vec![
                    PipelineFindingInput {
                        severity: "medium".to_string(),
                        category: "dead_code".to_string(),
                        file: Some("src/lib.rs".to_string()),
                        line: Some(1),
                        line_end: None,
                        summary: "Unused helper".to_string(),
                        detail: None,
                        evidence_snippet: None,
                        suggestion: Some("Remove helper".to_string()),
                    },
                    PipelineFindingInput {
                        severity: "low".to_string(),
                        category: "style".to_string(),
                        file: Some("src/lib.rs".to_string()),
                        line: Some(1),
                        line_end: None,
                        summary: "False alarm".to_string(),
                        detail: None,
                        evidence_snippet: None,
                        suggestion: None,
                    },
                ],
                raw_report_markdown: "audit".to_string(),
            },
        )
        .unwrap();

        let triaged = triage_audit_review(
            &conn,
            &audit.id,
            TriageReviewRequest {
                updates: vec![
                    crate::dto::pipeline::TriageFindingUpdate {
                        finding_id: audit.findings[0].id.clone(),
                        status: "verified_true".to_string(),
                        triage_note: Some("Confirmed unused".to_string()),
                        verified_by_session_id: Some("ver-1".to_string()),
                    },
                    crate::dto::pipeline::TriageFindingUpdate {
                        finding_id: audit.findings[1].id.clone(),
                        status: "false_positive".to_string(),
                        triage_note: Some("Used by macro".to_string()),
                        verified_by_session_id: Some("ver-1".to_string()),
                    },
                ],
            },
        )
        .unwrap();
        assert_eq!(triaged.findings[0].status, "verified_true");
        assert_eq!(triaged.findings[1].status, "false_positive");

        // Role precision stats computed cleanly (gpt-test has 2 verified_true out of 3 triaged findings -> 66.7%)
        let roles = list_role_profiles(&conn).unwrap();
        assert!(roles
            .iter()
            .any(|r| r.role_key == "auditor_hygiene" && !r.precision_stats.is_empty()));

        let cleanup =
            spawn_cleanup_slice(&conn, &audit.id, SpawnCleanupSliceRequest::default()).unwrap();
        assert_eq!(cleanup.scope_kind, "hygiene");
        assert!(!get_run_detail(&conn, &detail.run.id).unwrap().run.audit_due);

        // 10. Safe git revert -m 1 works cleanly on merged slice
        let reverted = revert_merged_slice(&conn, &merged.id).unwrap();
        assert_eq!(reverted.status, "rework");

        // 11. Guardrail templates exist for all 4 clients
        for c in ["antigravity", "codex", "claude", "t3"] {
            let tpl = get_guardrail_template(c).unwrap();
            assert!(!tpl.markdown.is_empty());
        }
    }
}
