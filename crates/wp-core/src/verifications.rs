use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;

use chrono::Utc;
use rusqlite::{params, Connection};
use uuid::Uuid;

use crate::dto::github::GitHubCiRunDto;
use crate::dto::progress::{
    CommitVerificationDto, CommitVerificationGroupDto, ProjectVerificationsResponse,
    RecordVerificationRequest, VerificationKind, VerificationStatus,
};
use crate::error::{WpError, WpResult};
use crate::friction::sanitize_text_with_paths;
use crate::git::configure_background_command;
use crate::projects::resolve_project;

const MAX_LOG_EXCERPT_BYTES: usize = 16 * 1024;
const MAX_LABEL_CHARS: usize = 80;
const MAX_SUMMARY_CHARS: usize = 400;
const MAX_COMMAND_CHARS: usize = 512;

fn truncate_utf8_bytes(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…\n[truncated]", &raw[..end])
}

fn trim_opt(raw: Option<String>, max_chars: usize) -> Option<String> {
    raw.and_then(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else if t.chars().count() > max_chars {
            Some(t.chars().take(max_chars).collect())
        } else {
            Some(t.to_string())
        }
    })
}

fn validate_commit_sha(raw: &str) -> WpResult<String> {
    let clean = raw.trim();
    if clean.len() < 6 || clean.len() > 64 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(WpError::Validation(
            "commit_sha must be 6..=64 hex characters".to_string(),
        ));
    }
    Ok(clean.to_ascii_lowercase())
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

fn git_head_and_branch(local_path: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(dir) = local_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let path = Path::new(dir);
    if !path.is_dir() {
        return (None, None);
    }

    let run_git = |args: &[&str]| -> Option<String> {
        let mut cmd = Command::new("git");
        configure_background_command(&mut cmd);
        cmd.arg("-C")
            .arg(path)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args);
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if val.is_empty() {
            None
        } else {
            Some(val)
        }
    };

    let head = run_git(&["rev-parse", "HEAD"]).map(|s| s.to_ascii_lowercase());
    let branch = run_git(&["rev-parse", "--abbrev-ref", "HEAD"]);
    (head, branch)
}

fn git_commit_exists(local_path: Option<&str>, sha: &str) -> Option<bool> {
    let dir = local_path.map(str::trim).filter(|s| !s.is_empty())?;
    let path = Path::new(dir);
    if !path.is_dir() || !path.join(".git").exists() {
        // Also allow worktrees/nested git repos via rev-parse check
        let mut probe = Command::new("git");
        configure_background_command(&mut probe);
        probe
            .arg("-C")
            .arg(path)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["rev-parse", "--is-inside-work-tree"]);
        let ok = probe.output().ok().is_some_and(|o| o.status.success());
        if !ok {
            return None;
        }
    }

    let mut cmd = Command::new("git");
    configure_background_command(&mut cmd);
    cmd.arg("-C")
        .arg(path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["cat-file", "-e", &format!("{sha}^{{commit}}")]);
    cmd.output().ok().map(|o| o.status.success())
}

fn sanitize_optional_excerpt(raw: Option<String>, sensitive_paths: &[String]) -> Option<String> {
    let text = raw?.trim().to_string();
    if text.is_empty() {
        return None;
    }
    let sanitized = sanitize_text_with_paths(&text, sensitive_paths).sanitized;
    Some(truncate_utf8_bytes(&sanitized, MAX_LOG_EXCERPT_BYTES))
}

fn sanitize_optional_text(
    raw: Option<String>,
    sensitive_paths: &[String],
    max_chars: usize,
) -> Option<String> {
    let trimmed = trim_opt(raw, max_chars)?;
    Some(sanitize_text_with_paths(&trimmed, sensitive_paths).sanitized)
}

fn row_to_dto(row: &rusqlite::Row<'_>) -> rusqlite::Result<CommitVerificationDto> {
    let kind_raw: String = row.get(5)?;
    let status_raw: String = row.get(6)?;
    Ok(CommitVerificationDto {
        id: row.get(0)?,
        project_id: row.get(1)?,
        commit_sha: row.get(2)?,
        commit_short: row.get(3)?,
        branch: row.get(4)?,
        check_kind: VerificationKind::from_str_lossy(&kind_raw).unwrap_or(VerificationKind::Custom),
        status: VerificationStatus::from_str_lossy(&status_raw)
            .unwrap_or(VerificationStatus::Skipped),
        label: row.get(7)?,
        command: row.get(8)?,
        exit_code: row.get(9)?,
        summary: row.get(10)?,
        log_excerpt: row.get(11)?,
        source: row.get(12)?,
        external_url: row.get(13)?,
        created_at: row.get(14)?,
    })
}

pub fn record_commit_verification(
    conn: &Connection,
    project_id_or_slug: &str,
    req: RecordVerificationRequest,
) -> WpResult<CommitVerificationDto> {
    let project = resolve_project(conn, 7, project_id_or_slug)?;
    let check_kind = VerificationKind::from_str_lossy(&req.check_kind).ok_or_else(|| {
        WpError::Validation(format!(
            "invalid check_kind '{}' (expected build|test|lint|host_test|ci|custom)",
            req.check_kind
        ))
    })?;
    let status = VerificationStatus::from_str_lossy(&req.status).ok_or_else(|| {
        WpError::Validation(format!(
            "invalid status '{}' (expected pass|fail|running|skipped)",
            req.status
        ))
    })?;

    let (head_sha, head_branch) = git_head_and_branch(project.local_path.as_deref());
    let commit_sha = match req
        .commit_sha
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => validate_commit_sha(raw)?,
        None => head_sha.ok_or_else(|| {
            WpError::Validation(
                "commit_sha is required when project has no readable local git HEAD".to_string(),
            )
        })?,
    };
    let commit_short = short_sha(&commit_sha);
    let branch = trim_opt(req.branch, 120).or(head_branch);

    let sensitive_paths: Vec<String> = project.local_path.iter().cloned().collect();
    let label = trim_opt(req.label, MAX_LABEL_CHARS)
        .unwrap_or_else(|| check_kind.default_label().to_string());
    let command = sanitize_optional_text(req.command, &sensitive_paths, MAX_COMMAND_CHARS);
    let summary = sanitize_optional_text(req.summary, &sensitive_paths, MAX_SUMMARY_CHARS);
    let log_excerpt = sanitize_optional_excerpt(req.log_excerpt, &sensitive_paths);
    let source = trim_opt(req.source, 40).unwrap_or_else(|| "manual".to_string());
    let external_url = trim_opt(req.external_url, 512);
    let id = Uuid::new_v4().to_string();
    let created_at = Utc::now().to_rfc3339();

    if external_url.is_some() {
        conn.execute(
            "INSERT INTO commit_verifications (
                id, project_id, commit_sha, commit_short, branch, check_kind, status,
                label, command, exit_code, summary, log_excerpt, source, external_url, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(project_id, commit_sha, source, external_url)
             WHERE external_url IS NOT NULL AND external_url != ''
             DO UPDATE SET
                status = excluded.status,
                label = excluded.label,
                branch = COALESCE(excluded.branch, commit_verifications.branch),
                summary = COALESCE(excluded.summary, commit_verifications.summary),
                created_at = excluded.created_at",
            params![
                id,
                project.id,
                commit_sha,
                commit_short,
                branch,
                check_kind.as_str(),
                status.as_str(),
                label,
                command,
                req.exit_code,
                summary,
                log_excerpt,
                source,
                external_url,
                created_at,
            ],
        )?;
    } else {
        conn.execute(
            "INSERT INTO commit_verifications (
                id, project_id, commit_sha, commit_short, branch, check_kind, status,
                label, command, exit_code, summary, log_excerpt, source, external_url, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, ?14)",
            params![
                id,
                project.id,
                commit_sha,
                commit_short,
                branch,
                check_kind.as_str(),
                status.as_str(),
                label,
                command,
                req.exit_code,
                summary,
                log_excerpt,
                source,
                created_at,
            ],
        )?;
    }

    Ok(CommitVerificationDto {
        id,
        project_id: project.id,
        commit_sha,
        commit_short,
        branch,
        check_kind,
        status,
        label,
        command,
        exit_code: req.exit_code,
        summary,
        log_excerpt,
        source,
        external_url,
        created_at,
    })
}

pub fn ingest_github_ci_runs_for_repo(
    conn: &Connection,
    owner_repo: &str,
    ci_runs: &[GitHubCiRunDto],
) -> WpResult<usize> {
    let repo_key = owner_repo.trim().to_ascii_lowercase();
    if repo_key.is_empty() || ci_runs.is_empty() {
        return Ok(0);
    }

    let mut stmt =
        conn.prepare("SELECT id FROM projects WHERE lower(COALESCE(github_repo, '')) = ?1")?;
    let project_ids: Vec<String> = stmt
        .query_map([&repo_key], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if project_ids.is_empty() {
        return Ok(0);
    }

    let mut ingested = 0usize;
    for project_id in project_ids {
        for run in ci_runs {
            let Some(raw_sha) = run
                .head_sha
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Ok(commit_sha) = validate_commit_sha(raw_sha) else {
                continue;
            };
            let status = if run.status.eq_ignore_ascii_case("completed") {
                match run.conclusion.as_deref().unwrap_or("") {
                    "success" => VerificationStatus::Pass,
                    "failure" | "timed_out" | "action_required" => VerificationStatus::Fail,
                    _ => VerificationStatus::Skipped,
                }
            } else {
                VerificationStatus::Running
            };

            let summary = format!(
                "{} ({})",
                run.name,
                run.conclusion.as_deref().unwrap_or(run.status.as_str())
            );
            let _ = conn.execute(
                "INSERT INTO commit_verifications (
                    id, project_id, commit_sha, commit_short, branch, check_kind, status,
                    label, command, exit_code, summary, log_excerpt, source, external_url, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'ci', ?6, ?7, NULL, NULL, ?8, NULL, 'github_ci', ?9, ?10)
                 ON CONFLICT(project_id, commit_sha, source, external_url)
                 WHERE external_url IS NOT NULL AND external_url != ''
                 DO UPDATE SET
                    status = excluded.status,
                    label = excluded.label,
                    branch = COALESCE(excluded.branch, commit_verifications.branch),
                    summary = excluded.summary",
                params![
                    Uuid::new_v4().to_string(),
                    project_id,
                    commit_sha,
                    short_sha(&commit_sha),
                    run.head_branch,
                    status.as_str(),
                    trim_opt(Some(run.name.clone()), MAX_LABEL_CHARS).unwrap_or_else(|| "GitHub CI".to_string()),
                    trim_opt(Some(summary), MAX_SUMMARY_CHARS),
                    run.html_url,
                    run.created_at,
                ],
            )?;
            ingested += 1;
        }
    }

    Ok(ingested)
}

pub fn list_project_verifications(
    conn: &Connection,
    project_id_or_slug: &str,
    limit_commits: Option<usize>,
) -> WpResult<ProjectVerificationsResponse> {
    let project = resolve_project(conn, 7, project_id_or_slug)?;
    let (current_head_sha, current_branch) = git_head_and_branch(project.local_path.as_deref());
    let limit = limit_commits.unwrap_or(10).clamp(1, 50);

    let mut stmt = conn.prepare(
        "SELECT id, project_id, commit_sha, commit_short, branch, check_kind, status,
                label, command, exit_code, summary, log_excerpt, source, external_url, created_at
         FROM commit_verifications
         WHERE project_id = ?1
         ORDER BY created_at DESC",
    )?;
    let all_rows: Vec<CommitVerificationDto> = stmt
        .query_map([&project.id], row_to_dto)?
        .collect::<Result<Vec<_>, _>>()?;

    let mut grouped_order: Vec<String> = Vec::new();
    let mut grouped_map: HashMap<String, Vec<CommitVerificationDto>> = HashMap::new();
    for row in all_rows {
        if !grouped_map.contains_key(&row.commit_sha) {
            if grouped_order.len() >= limit {
                continue;
            }
            grouped_order.push(row.commit_sha.clone());
        }
        grouped_map
            .entry(row.commit_sha.clone())
            .or_default()
            .push(row);
    }

    // Ensure current HEAD commit appears first if present in results.
    if let Some(ref head) = current_head_sha {
        if let Some(pos) = grouped_order
            .iter()
            .position(|sha| sha.eq_ignore_ascii_case(head) || head.starts_with(sha))
        {
            let head_entry = grouped_order.remove(pos);
            grouped_order.insert(0, head_entry);
        }
    }

    let mut groups = Vec::with_capacity(grouped_order.len());
    for sha in grouped_order {
        let checks = grouped_map.remove(&sha).unwrap_or_default();
        let latest_at = checks
            .first()
            .map(|c| c.created_at.clone())
            .unwrap_or_default();
        let commit_short = checks
            .first()
            .map(|c| c.commit_short.clone())
            .unwrap_or_else(|| short_sha(&sha));
        let branch = checks.iter().find_map(|c| c.branch.clone());
        let is_current_head = current_head_sha.as_ref().is_some_and(|head| {
            head.eq_ignore_ascii_case(&sha) || head.starts_with(&sha) || sha.starts_with(head)
        });
        let is_stale_sha = if is_current_head {
            false
        } else {
            git_commit_exists(project.local_path.as_deref(), &sha) == Some(false)
        };

        // Roll up overall status from the latest check per (check_kind, label)
        // using severity ordering: Fail > Running > Pass > Skipped.
        let mut latest_by_slot: BTreeMap<(String, String), VerificationStatus> = BTreeMap::new();
        for ch in &checks {
            let slot = (ch.check_kind.as_str().to_string(), ch.label.clone());
            latest_by_slot.entry(slot).or_insert(ch.status);
        }
        let overall_status = latest_by_slot
            .values()
            .copied()
            .max()
            .unwrap_or(VerificationStatus::Skipped);

        groups.push(CommitVerificationGroupDto {
            commit_sha: sha,
            commit_short,
            branch,
            is_current_head,
            is_stale_sha,
            overall_status,
            latest_at,
            checks,
        });
    }

    Ok(ProjectVerificationsResponse {
        project_id: project.id,
        current_head_sha,
        current_branch,
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use crate::dto::common::ProjectStatus;
    use crate::dto::projects::CreateProjectRequest;
    use crate::projects::create_project;
    use tempfile::TempDir;

    fn setup_project() -> (TempDir, Connection, String) {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();
        let proj = create_project(
            &conn,
            tmp.path(),
            7,
            CreateProjectRequest {
                name: "Audio Plugin".to_string(),
                slug: Some("audio-plugin".to_string()),
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: Some("Fix click noise".to_string()),
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();
        conn.execute(
            "UPDATE projects SET github_repo = 'octo/audio-plugin' WHERE id = ?1",
            [&proj.id],
        )
        .unwrap();
        (tmp, conn, proj.id)
    }

    #[test]
    fn records_pass_and_fail_independently_per_commit_and_rolls_up_worst() {
        let (_tmp, conn, pid) = setup_project();
        let sha = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

        record_commit_verification(
            &conn,
            &pid,
            RecordVerificationRequest {
                commit_sha: Some(sha.to_string()),
                branch: Some("main".to_string()),
                check_kind: "build".to_string(),
                status: "pass".to_string(),
                label: Some("插件编译".to_string()),
                command: Some("cargo build --release".to_string()),
                exit_code: Some(0),
                ..Default::default()
            },
        )
        .unwrap();

        record_commit_verification(
            &conn,
            &pid,
            RecordVerificationRequest {
                commit_sha: Some(sha.to_string()),
                branch: Some("main".to_string()),
                check_kind: "test".to_string(),
                status: "pass".to_string(),
                label: Some("单元测试".to_string()),
                ..Default::default()
            },
        )
        .unwrap();

        let fake_sk = format!("{}1234567890abcdef1234567890abcdef", "sk-");
        record_commit_verification(
            &conn,
            &pid,
            RecordVerificationRequest {
                commit_sha: Some(sha.to_string()),
                branch: Some("main".to_string()),
                check_kind: "host_test".to_string(),
                status: "fail".to_string(),
                label: Some("宿主实测".to_string()),
                summary: Some("VST3 宿主中仍有爆音".to_string()),
                log_excerpt: Some(format!("token {fake_sk} failed")),
                ..Default::default()
            },
        )
        .unwrap();

        let listed = list_project_verifications(&conn, &pid, Some(10)).unwrap();
        assert_eq!(listed.groups.len(), 1);
        let group = &listed.groups[0];
        assert_eq!(group.commit_sha, sha);
        assert_eq!(group.checks.len(), 3);
        assert_eq!(group.overall_status, VerificationStatus::Fail);
        let host_chk = group
            .checks
            .iter()
            .find(|c| c.check_kind == VerificationKind::HostTest)
            .unwrap();
        assert!(!host_chk
            .log_excerpt
            .as_deref()
            .unwrap()
            .contains(&fake_sk[..13]));
    }

    #[test]
    fn truncates_large_excerpts_to_16kb_and_ingests_github_ci_deduped() {
        let (_tmp, conn, pid) = setup_project();
        let sha = "1234567890abcdef1234567890abcdef12345678";
        let huge = "x".repeat(32 * 1024);
        let rec = record_commit_verification(
            &conn,
            &pid,
            RecordVerificationRequest {
                commit_sha: Some(sha.to_string()),
                check_kind: "test".to_string(),
                status: "fail".to_string(),
                log_excerpt: Some(huge),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rec.log_excerpt.as_deref().unwrap().len() <= MAX_LOG_EXCERPT_BYTES + 32);

        let ci = vec![GitHubCiRunDto {
            id: 42,
            name: "CI".to_string(),
            status: "completed".to_string(),
            conclusion: Some("success".to_string()),
            head_branch: Some("main".to_string()),
            head_sha: Some(sha.to_string()),
            html_url: "https://github.com/octo/audio-plugin/actions/runs/42".to_string(),
            created_at: Utc::now().to_rfc3339(),
        }];
        assert_eq!(
            ingest_github_ci_runs_for_repo(&conn, "octo/audio-plugin", &ci).unwrap(),
            1
        );
        assert_eq!(
            ingest_github_ci_runs_for_repo(&conn, "octo/audio-plugin", &ci).unwrap(),
            1
        );
        let listed = list_project_verifications(&conn, &pid, Some(10)).unwrap();
        let ci_checks: Vec<_> = listed.groups[0]
            .checks
            .iter()
            .filter(|c| c.source == "github_ci")
            .collect();
        assert_eq!(ci_checks.len(), 1);
        assert_eq!(ci_checks[0].status, VerificationStatus::Pass);
    }
}
