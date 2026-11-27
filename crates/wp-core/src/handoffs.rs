use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection};
use uuid::Uuid;

use crate::capsule::format_capsule;
use crate::context::{inspect_health, summarize_budget};
use crate::dto::common::ClientSource;
use crate::dto::git::GitStatusDto;
use crate::dto::git::GitUncommittedWarning;
use crate::dto::mcp::{GetProjectContextOutput, HandoffUpdateInput, HandoffUpdateOutput};
use crate::dto::projects::{HandoffDto, ProjectDto};
use crate::error::{WpError, WpResult};
use crate::git::{inspect_status_excluding, uncommitted_warning_excluding};
use crate::projects::{get_project_by_id, resolve_project, to_summary_ref};
use crate::sync::managed_block::validate_no_managed_markers;
use crate::workspace::{append_decision_entry, atomic_write_bytes, project_dir, update_status_md};

pub trait HandoffSyncAdapter: Send + Sync {
    fn validate_project_handoff(
        &self,
        _project: &ProjectDto,
        _rendered_block: &str,
    ) -> WpResult<()> {
        Ok(())
    }

    fn sync_project_handoff(
        &self,
        project: &ProjectDto,
        rendered_block: &str,
    ) -> WpResult<Vec<String>>;
}

#[derive(Debug, Default)]
pub struct NoopHandoffSyncAdapter;

impl HandoffSyncAdapter for NoopHandoffSyncAdapter {
    fn sync_project_handoff(
        &self,
        _project: &ProjectDto,
        _rendered_block: &str,
    ) -> WpResult<Vec<String>> {
        Ok(Vec::new())
    }
}

pub(crate) fn sanitize_single_line(s: &str) -> String {
    s.replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

pub fn render_handoff_block(
    project: &ProjectDto,
    handoff: &HandoffDto,
    git_summary: &str,
    est_tokens: usize,
    stale_days: i64,
) -> String {
    let mut lines: Vec<String> = Vec::with_capacity(22);
    lines.push("## Latest Handoff Summary".to_string());
    lines.push(String::new());
    lines.push(format!(
        "- Project: {} (`{}`)",
        sanitize_single_line(&project.name),
        project.slug
    ));
    lines.push(format!("- Status: `{}`", project.status.as_str()));
    lines.push(format!(
        "- Updated: `{}`",
        sanitize_single_line(&handoff.created_at)
    ));
    lines.push(format!("- Client: `{}`", handoff.client_source.as_str()));
    lines.push(format!(
        "- Path: `{}`",
        project
            .local_path
            .as_deref()
            .map(sanitize_single_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(unset)".to_string())
    ));
    lines.push(format!(
        "- Next Action: {}",
        handoff
            .next_action
            .as_deref()
            .or(project.next_action.as_deref())
            .map(sanitize_single_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(none)".to_string())
    ));
    lines.push(format!(
        "- Decision: {}",
        handoff
            .decision
            .as_deref()
            .map(sanitize_single_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(none)".to_string())
    ));
    lines.push(format!(
        "- Git State: {}",
        sanitize_single_line(git_summary)
    ));
    lines.push(format!("- Stalled: {}", project.stalled));
    lines.push(String::new());
    lines.push("### Summary".to_string());
    for s in handoff.summary_lines.iter().take(5) {
        let clean = sanitize_single_line(s);
        if !clean.is_empty() {
            lines.push(format!("- {clean}"));
        }
    }
    lines.push(String::new());
    if let Some(cmd) = project.quick_commands.first() {
        lines.push(format!(
            "- Quick Cmd ({}): `{}`",
            sanitize_single_line(&cmd.label),
            sanitize_single_line(&cmd.command)
        ));
    } else {
        lines.push("- Quick Cmd: (none)".to_string());
    }
    lines.push(format!(
        "- Context Budget: ~{est_tokens} tokens ({stale_days}d stale)"
    ));
    lines.push(format!(
        "- Handoff ID: `{}`",
        sanitize_single_line(&handoff.id)
    ));
    let joined = lines.join("\n");
    let capped: Vec<&str> = joined.split('\n').take(25).collect();
    capped.join("\n")
}

fn project_sync_exclude_paths(project: &ProjectDto) -> Vec<std::path::PathBuf> {
    project
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .map(crate::sync::project_sync_target_paths)
        .unwrap_or_default()
}

pub(crate) fn inspect_project_git_status(project: &ProjectDto) -> WpResult<GitStatusDto> {
    let exclude_paths = project_sync_exclude_paths(project);
    inspect_status_excluding(project.local_path.as_deref(), &exclude_paths)
}

fn project_uncommitted_warning(project: &ProjectDto) -> GitUncommittedWarning {
    let exclude_paths = project_sync_exclude_paths(project);
    uncommitted_warning_excluding(project.local_path.as_deref(), &exclude_paths)
}

pub fn render_latest_handoff_block_for_project(
    data_root: &Path,
    project: &ProjectDto,
    handoff: &HandoffDto,
    budget_threshold_tokens: usize,
) -> WpResult<String> {
    let warn = project_uncommitted_warning(project);
    let preliminary = render_handoff_block(project, handoff, &warn.summary, 0, project.stale_days);
    let health = inspect_health(
        data_root,
        &project.id,
        &project.slug,
        Some(&preliminary),
        budget_threshold_tokens,
    )?;
    let budget = summarize_budget(&health);
    Ok(render_handoff_block(
        project,
        handoff,
        &warn.summary,
        budget.est_tokens,
        budget.stale_days,
    ))
}

struct FileSnapshot {
    path: std::path::PathBuf,
    prev_bytes: Option<Vec<u8>>,
}

impl FileSnapshot {
    fn capture(path: std::path::PathBuf) -> WpResult<Self> {
        let prev_bytes = if path.exists() {
            Some(std::fs::read(&path)?)
        } else {
            None
        };
        Ok(Self { path, prev_bytes })
    }

    fn restore(&self) {
        match &self.prev_bytes {
            Some(bytes) => {
                let _ = atomic_write_bytes(&self.path, bytes);
            }
            None => {
                if self.path.exists() {
                    let _ = std::fs::remove_file(&self.path);
                }
            }
        }
    }
}

pub fn handoff_update(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    budget_threshold_tokens: usize,
    sync_adapter: &dyn HandoffSyncAdapter,
    input: HandoffUpdateInput,
) -> WpResult<HandoffUpdateOutput> {
    let summary_lines: Vec<String> = input
        .summary_lines
        .into_iter()
        .map(|s| sanitize_single_line(&s))
        .filter(|s| !s.is_empty())
        .collect();
    if !(3..=5).contains(&summary_lines.len()) {
        return Err(WpError::Validation(
            "summary_lines must contain 3..=5 non-empty lines".to_string(),
        ));
    }
    for line in &summary_lines {
        validate_no_managed_markers(line, "summary_lines")?;
    }

    let project = resolve_project(conn, stale_threshold_days, &input.project_slug_or_path)?;
    let handoff_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let next_action = input
        .next_action
        .map(|s| sanitize_single_line(&s))
        .filter(|s| !s.is_empty());
    if let Some(ref na) = next_action {
        validate_no_managed_markers(na, "next_action")?;
    }
    let decision = input
        .decision
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref dec) = decision {
        validate_no_managed_markers(dec, "decision")?;
    }

    let effective_next = next_action.clone().or_else(|| project.next_action.clone());
    let summary_joined = summary_lines.join("\n");
    let summary_json = serde_json::to_string(&summary_lines)?;

    let git_status = inspect_project_git_status(&project).ok();
    let git_line = match &git_status {
        Some(st) if st.is_git_repo => {
            let branch = st.branch.as_deref().unwrap_or("unborn");
            if st.dirty {
                format!("Dirty: {} changed ({branch})", st.changed_files)
            } else {
                format!("Clean ({branch})")
            }
        }
        _ => "N/A".to_string(),
    };

    let handoff_dto = HandoffDto {
        id: handoff_id.clone(),
        project_id: project.id.clone(),
        client_source: input.client_source,
        summary_lines: summary_lines.clone(),
        decision: decision.clone(),
        next_action: effective_next.clone(),
        created_at: now.clone(),
    };

    // Build preliminary updated project view for preflight validation, capsule & rendered block
    let mut updated_proj_preview = project.clone();
    updated_proj_preview.next_action = effective_next.clone();
    updated_proj_preview.last_activity_at = now.clone();
    updated_proj_preview.updated_at = now.clone();
    updated_proj_preview.stale_days = 0;
    updated_proj_preview.stalled = false;
    updated_proj_preview.latest_handoff_summary = Some(summary_joined.clone());
    updated_proj_preview.latest_client_source = Some(input.client_source);

    // Pre-validate project sync targets BEFORE mutating STATUS.md, DECISIONS.md, or SQLite
    let preflight_block = render_latest_handoff_block_for_project(
        data_root,
        &updated_proj_preview,
        &handoff_dto,
        budget_threshold_tokens,
    )?;
    sync_adapter.validate_project_handoff(&updated_proj_preview, &preflight_block)?;

    let proj_dir = project_dir(data_root, &project.slug)?;
    let status_snapshot = FileSnapshot::capture(proj_dir.join("STATUS.md"))?;
    let decisions_snapshot = FileSnapshot::capture(proj_dir.join("DECISIONS.md"))?;
    let restore_markdown = || {
        status_snapshot.restore();
        decisions_snapshot.restore();
    };

    if let Err(err) = update_status_md(
        data_root,
        &project.slug,
        &project.name,
        project.status,
        effective_next.as_deref(),
        &now,
        Some((
            &now,
            input.client_source,
            &summary_lines,
            decision.as_deref(),
        )),
    ) {
        restore_markdown();
        return Err(err);
    }

    if let Some(ref dec) = decision {
        if let Err(err) = append_decision_entry(
            data_root,
            &project.slug,
            &project.name,
            &now,
            input.client_source,
            dec,
        ) {
            restore_markdown();
            return Err(err);
        }
    }

    let rendered_block = match render_latest_handoff_block_for_project(
        data_root,
        &updated_proj_preview,
        &handoff_dto,
        budget_threshold_tokens,
    ) {
        Ok(b) => b,
        Err(err) => {
            restore_markdown();
            return Err(err);
        }
    };
    if let Err(err) = sync_adapter.validate_project_handoff(&updated_proj_preview, &rendered_block)
    {
        restore_markdown();
        return Err(err);
    }

    let capsule_health = match inspect_health(
        data_root,
        &project.id,
        &project.slug,
        None,
        budget_threshold_tokens,
    ) {
        Ok(h) => h,
        Err(err) => {
            restore_markdown();
            return Err(err);
        }
    };
    let capsule_budget = summarize_budget(&capsule_health);
    let capsule = format_capsule(
        &updated_proj_preview,
        Some(&handoff_dto),
        &git_line,
        &capsule_budget,
    );

    if let Err(err) = conn.execute_batch("BEGIN IMMEDIATE;") {
        restore_markdown();
        return Err(err.into());
    }
    let db_res = (|| -> WpResult<ProjectDto> {
        conn.execute(
            "INSERT INTO handoffs (
                id, project_id, client_source, summary_lines_json, decision, next_action, capsule_text, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                handoff_id,
                project.id,
                input.client_source.as_str(),
                summary_json,
                decision,
                effective_next,
                capsule,
                now,
            ],
        )?;

        conn.execute(
            "UPDATE projects
             SET next_action = ?1,
                 last_activity_at = ?2,
                 updated_at = ?2,
                 latest_handoff_summary = ?3,
                 latest_client_source = ?4
             WHERE id = ?5",
            params![
                effective_next,
                now,
                summary_joined,
                input.client_source.as_str(),
                project.id,
            ],
        )?;

        get_project_by_id(conn, stale_threshold_days, &project.id)
    })();

    let updated_project = match db_res {
        Ok(p) => {
            if let Err(err) = conn.execute_batch("COMMIT;") {
                let _ = conn.execute_batch("ROLLBACK;");
                restore_markdown();
                return Err(err.into());
            }
            p
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            restore_markdown();
            return Err(err);
        }
    };

    let synced_targets = match sync_adapter.sync_project_handoff(&updated_project, &rendered_block)
    {
        Ok(targets) => targets,
        Err(err) => {
            if conn.execute_batch("BEGIN IMMEDIATE;").is_ok() {
                let _ = conn.execute("DELETE FROM handoffs WHERE id = ?1", params![handoff_id]);
                let _ = conn.execute(
                    "UPDATE projects
                     SET next_action = ?1,
                         last_activity_at = ?2,
                         updated_at = ?3,
                         latest_handoff_summary = ?4,
                         latest_client_source = ?5
                     WHERE id = ?6",
                    params![
                        project.next_action,
                        project.last_activity_at,
                        project.updated_at,
                        project.latest_handoff_summary,
                        project.latest_client_source.map(|c| c.as_str()),
                        project.id,
                    ],
                );
                let _ = conn.execute_batch("COMMIT;");
            }
            restore_markdown();
            return Err(err);
        }
    };

    Ok(HandoffUpdateOutput {
        handoff_id,
        status_updated: true,
        synced_targets,
        capsule,
    })
}

pub fn list_recent_handoffs(
    conn: &Connection,
    project_id: &str,
    limit: usize,
) -> WpResult<Vec<HandoffDto>> {
    let clamped_limit = limit.clamp(1, 200) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, project_id, client_source, summary_lines_json, decision, next_action, created_at
         FROM handoffs
         WHERE project_id = ?1
         ORDER BY created_at DESC, id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![project_id, clamped_limit], row_to_handoff_dto)?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item?);
    }
    Ok(out)
}

pub fn get_project_context(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    budget_threshold_tokens: usize,
    project_slug_or_path: &str,
) -> WpResult<GetProjectContextOutput> {
    let project = resolve_project(conn, stale_threshold_days, project_slug_or_path)?;
    let dir = project_dir(data_root, &project.slug)?;
    let status_path = dir.join("STATUS.md");
    let status_md = if status_path.exists() {
        std::fs::read_to_string(&status_path)?
    } else {
        String::new()
    };
    let recent_handoffs = list_recent_handoffs(conn, &project.id, 5)?;
    let git_uncommitted_warning = project_uncommitted_warning(&project);

    let latest_block = recent_handoffs.first().map(|h| {
        render_handoff_block(
            &project,
            h,
            &git_uncommitted_warning.summary,
            0,
            project.stale_days,
        )
    });
    let health = inspect_health(
        data_root,
        &project.id,
        &project.slug,
        latest_block.as_deref(),
        budget_threshold_tokens,
    )?;
    let context_budget = summarize_budget(&health);

    Ok(GetProjectContextOutput {
        pending_next_action: project.next_action.clone(),
        project: to_summary_ref(&project),
        status_md,
        recent_handoffs,
        git_uncommitted_warning,
        context_budget,
    })
}

pub(crate) fn row_to_handoff_dto(row: &rusqlite::Row<'_>) -> rusqlite::Result<HandoffDto> {
    let client_str: String = row.get(2)?;
    let client_source = ClientSource::from_db_str(&client_str).unwrap_or(ClientSource::Manual);
    let lines_json: String = row.get(3)?;
    let summary_lines: Vec<String> = serde_json::from_str(&lines_json).unwrap_or_default();
    Ok(HandoffDto {
        id: row.get(0)?,
        project_id: row.get(1)?,
        client_source,
        summary_lines,
        decision: row.get(4)?,
        next_action: row.get(5)?,
        created_at: row.get(6)?,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use tempfile::TempDir;

    use crate::dto::common::{ClientSource, ProjectStatus};
    use crate::dto::mcp::{GetProjectContextInput, HandoffUpdateInput};
    use crate::dto::projects::CreateProjectRequest;
    use crate::WpCore;

    fn run_git(repo: &Path, args: &[&str]) {
        let mut cmd = Command::new("git");
        crate::git::configure_background_command(&mut cmd);
        let out = cmd
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git invocation");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn get_project_context_ignores_managed_sync_targets_but_flags_real_dirty_files() {
        let tmp = TempDir::new().unwrap();
        let data_dir = tmp.path().join("data");
        let repo_dir = tmp.path().join("repo");
        std::fs::create_dir_all(repo_dir.join("src")).unwrap();

        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.name", "WP Test"]);
        run_git(&repo_dir, &["config", "user.email", "test@example.invalid"]);
        run_git(&repo_dir, &["config", "core.autocrlf", "false"]);
        std::fs::write(repo_dir.join("src").join("main.rs"), "fn main() {}\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "init"]);

        let core = WpCore::open(&data_dir).unwrap();
        core.create_project(CreateProjectRequest {
            name: "Context Exclusion Test".to_string(),
            slug: Some("ctx-excl".to_string()),
            description: None,
            status: Some(ProjectStatus::InProgress),
            next_action: Some("Stage 1".to_string()),
            local_path: Some(repo_dir.to_string_lossy().into_owned()),
            quick_commands: Vec::new(),
        })
        .unwrap();

        // First handoff creates managed sync files (AGENTS.md, GEMINI.md, .agents/rules/work-platform.md).
        core.handoff_update(HandoffUpdateInput {
            project_slug_or_path: "ctx-excl".to_string(),
            summary_lines: vec![
                "First handoff line 1".to_string(),
                "First handoff line 2".to_string(),
                "First handoff line 3".to_string(),
            ],
            next_action: Some("Stage 2".to_string()),
            client_source: ClientSource::Antigravity,
            decision: None,
        })
        .unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "commit managed files"]);

        // Second handoff modifies all 3 managed sync target files without touching src/main.rs.
        core.handoff_update(HandoffUpdateInput {
            project_slug_or_path: "ctx-excl".to_string(),
            summary_lines: vec![
                "Second handoff line 1".to_string(),
                "Second handoff line 2".to_string(),
                "Second handoff line 3".to_string(),
            ],
            next_action: Some("Stage 3".to_string()),
            client_source: ClientSource::Codex,
            decision: None,
        })
        .unwrap();

        let clean_ctx = core
            .get_project_context(GetProjectContextInput {
                project_slug_or_path: "ctx-excl".to_string(),
            })
            .unwrap();
        assert!(
            !clean_ctx.git_uncommitted_warning.dirty,
            "managed sync targets must not mark context dirty: {:?}",
            clean_ctx.git_uncommitted_warning
        );
        assert_eq!(clean_ctx.git_uncommitted_warning.changed_files, 0);

        // Modifying a real source file must still be flagged as dirty.
        std::fs::write(
            repo_dir.join("src").join("main.rs"),
            "fn main() { println!(\"dirty\"); }\n",
        )
        .unwrap();

        let dirty_ctx = core
            .get_project_context(GetProjectContextInput {
                project_slug_or_path: "ctx-excl".to_string(),
            })
            .unwrap();
        assert!(dirty_ctx.git_uncommitted_warning.dirty);
        assert_eq!(dirty_ctx.git_uncommitted_warning.changed_files, 1);
    }
}
