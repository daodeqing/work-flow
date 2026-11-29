use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::dto::git::{
    CreateWipRequest, GitFileChange, GitSnapshotDto, GitStatusDto, GitUncommittedWarning,
    GitWipResponse, GitWipRollbackResponse, RollbackWipRequest,
};
use crate::error::{WpError, WpResult};
use crate::projects::{normalize_path_key, resolve_project};

struct TempIndexGuard(PathBuf);

impl Drop for TempIndexGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn configure_background_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn git_cmd(repo_path: &Path) -> Command {
    let mut cmd = Command::new("git");
    configure_background_command(&mut cmd);
    cmd.arg("-C")
        .arg(repo_path)
        .arg("-c")
        .arg("core.quotePath=false")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

pub(crate) fn run_git_bytes(
    repo_path: &Path,
    args: &[&str],
    extra_env: Option<(&str, &Path)>,
) -> WpResult<(bool, Vec<u8>, String)> {
    let mut cmd = git_cmd(repo_path);
    cmd.args(args);
    if let Some((k, v)) = extra_env {
        cmd.env(k, v);
    }
    let output = cmd.output().map_err(|e| {
        WpError::Git(format!(
            "failed to invoke git in '{}': {e}",
            repo_path.display()
        ))
    })?;
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Ok((output.status.success(), output.stdout, stderr))
}

fn is_inside_work_tree(repo_path: &Path) -> WpResult<bool> {
    if !repo_path.exists() || !repo_path.is_dir() {
        return Ok(false);
    }
    let (ok, stdout, _) = run_git_bytes(repo_path, &["rev-parse", "--is-inside-work-tree"], None)?;
    if !ok {
        return Ok(false);
    }
    Ok(String::from_utf8_lossy(&stdout).trim() == "true")
}

fn current_branch(repo_path: &Path) -> Option<String> {
    if let Ok((true, out, _)) = run_git_bytes(repo_path, &["symbolic-ref", "--short", "HEAD"], None)
    {
        let s = String::from_utf8_lossy(&out).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    if let Ok((true, out, _)) =
        run_git_bytes(repo_path, &["rev-parse", "--abbrev-ref", "HEAD"], None)
    {
        let s = String::from_utf8_lossy(&out).trim().to_string();
        if !s.is_empty() && s != "HEAD" {
            return Some(s);
        }
    }
    None
}

fn head_oid(repo_path: &Path) -> Option<String> {
    if let Ok((true, out, _)) = run_git_bytes(repo_path, &["rev-parse", "--verify", "HEAD"], None) {
        let s = String::from_utf8_lossy(&out).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

pub fn inspect_status(repo_path: Option<&str>) -> WpResult<GitStatusDto> {
    inspect_status_inner(repo_path, &HashSet::new())
}

pub fn inspect_status_excluding(
    repo_path: Option<&str>,
    exclude_paths: &[PathBuf],
) -> WpResult<GitStatusDto> {
    let exclude_keys = build_exclude_keys(exclude_paths);
    inspect_status_inner(repo_path, &exclude_keys)
}

fn inspect_status_inner(
    repo_path: Option<&str>,
    exclude_keys: &HashSet<String>,
) -> WpResult<GitStatusDto> {
    let Some(raw_path) = repo_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(empty_non_git_status("No local repository path configured"));
    };
    let path = Path::new(raw_path);
    if !is_inside_work_tree(path)? {
        return Ok(empty_non_git_status("Not a Git repository"));
    }

    let toplevel = if exclude_keys.is_empty() {
        path.to_path_buf()
    } else {
        run_git_bytes(path, &["rev-parse", "--show-toplevel"], None)
            .ok()
            .and_then(|(ok, out, _)| {
                if ok {
                    let s = String::from_utf8_lossy(&out).trim().to_string();
                    if !s.is_empty() {
                        return Some(PathBuf::from(s));
                    }
                }
                None
            })
            .unwrap_or_else(|| path.to_path_buf())
    };
    let canon_toplevel = if exclude_keys.is_empty() {
        None
    } else {
        std::fs::canonicalize(&toplevel).ok()
    };
    let is_excluded = |rel: &str| -> bool {
        if exclude_keys.is_empty() {
            return false;
        }
        let key1 = normalize_path_key(&toplevel.join(rel).to_string_lossy());
        if exclude_keys.contains(&key1) {
            return true;
        }
        if let Some(ref ctop) = canon_toplevel {
            let key2 = normalize_path_key(&ctop.join(rel).to_string_lossy());
            if exclude_keys.contains(&key2) {
                return true;
            }
        }
        false
    };

    let branch = current_branch(path);
    let head = head_oid(path);

    let (ok_st, st_bytes, st_err) =
        run_git_bytes(path, &["status", "--porcelain=v2", "-z", "-uall"], None)?;
    if !ok_st {
        return Err(WpError::Git(format!("git status failed: {st_err}")));
    }

    let numstat_map = collect_numstat(path, head.is_some())?;
    let mut files = Vec::new();
    let mut staged = 0usize;
    let mut unstaged = 0usize;
    let mut untracked = 0usize;

    let tokens: Vec<&[u8]> = st_bytes.split(|&b| b == 0).collect();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        i += 1;
        if tok.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(tok);
        if let Some(rest) = line.strip_prefix("1 ") {
            let parts: Vec<&str> = rest.splitn(8, ' ').collect();
            if parts.len() == 8 {
                let xy = parts[0];
                let file_path = parts[7].to_string();
                if is_excluded(&file_path) {
                    continue;
                }
                let mut x_ch = '.';
                let mut y_ch = '.';
                let mut chars = xy.chars();
                if let Some(c) = chars.next() {
                    x_ch = c;
                }
                if let Some(c) = chars.next() {
                    y_ch = c;
                }
                if x_ch != '.' {
                    staged += 1;
                }
                if y_ch != '.' {
                    unstaged += 1;
                }
                let status_label = derive_status_code(x_ch, y_ch);
                let (ins, del) = numstat_map.get(&file_path).copied().unwrap_or((None, None));
                files.push(GitFileChange {
                    path: file_path,
                    status: status_label,
                    insertions: ins,
                    deletions: del,
                });
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            let parts: Vec<&str> = rest.splitn(9, ' ').collect();
            // Consume <origPath>
            if i < tokens.len() {
                i += 1;
            }
            if parts.len() == 9 {
                let xy = parts[0];
                let file_path = parts[8].to_string();
                if is_excluded(&file_path) {
                    continue;
                }
                let mut x_ch = '.';
                let mut y_ch = '.';
                let mut chars = xy.chars();
                if let Some(c) = chars.next() {
                    x_ch = c;
                }
                if let Some(c) = chars.next() {
                    y_ch = c;
                }
                if x_ch != '.' {
                    staged += 1;
                }
                if y_ch != '.' {
                    unstaged += 1;
                }
                let (ins, del) = numstat_map.get(&file_path).copied().unwrap_or((None, None));
                files.push(GitFileChange {
                    path: file_path,
                    status: "R".to_string(),
                    insertions: ins,
                    deletions: del,
                });
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            let parts: Vec<&str> = rest.splitn(10, ' ').collect();
            if parts.len() == 10 {
                let file_path = parts[9].to_string();
                if is_excluded(&file_path) {
                    continue;
                }
                unstaged += 1;
                files.push(GitFileChange {
                    path: file_path,
                    status: "U".to_string(),
                    insertions: None,
                    deletions: None,
                });
            }
        } else if let Some(file_path) = line.strip_prefix("? ") {
            if is_excluded(file_path) {
                continue;
            }
            untracked += 1;
            files.push(GitFileChange {
                path: file_path.to_string(),
                status: "??".to_string(),
                insertions: None,
                deletions: None,
            });
        }
    }

    let changed_files = files.len();
    let dirty = changed_files > 0;
    let branch_label = branch.as_deref().unwrap_or("unborn");
    let summary = if dirty {
        format!(
            "{changed_files} changed ({staged} staged, {unstaged} unstaged, {untracked} untracked) on {branch_label}"
        )
    } else {
        format!("Clean working tree on {branch_label}")
    };

    Ok(GitStatusDto {
        is_git_repo: true,
        branch,
        head_sha: head,
        dirty,
        changed_files,
        staged,
        unstaged,
        untracked,
        summary,
        files,
    })
}

pub fn uncommitted_warning(repo_path: Option<&str>) -> GitUncommittedWarning {
    uncommitted_warning_excluding(repo_path, &[])
}

fn build_exclude_keys(exclude_paths: &[PathBuf]) -> HashSet<String> {
    let mut exclude_keys = HashSet::new();
    for p in exclude_paths {
        let raw_str = p.to_string_lossy();
        let mut raw_clean = raw_str.trim().to_string();
        if cfg!(windows) {
            raw_clean = raw_clean.replace('/', "\\").to_lowercase();
        }
        if !raw_clean.is_empty() {
            exclude_keys.insert(raw_clean);
        }
        exclude_keys.insert(normalize_path_key(&raw_str));
        if let Some(canon) = crate::projects::canonicalize_best_effort(p) {
            exclude_keys.insert(normalize_path_key(&canon.to_string_lossy()));
        }
    }
    exclude_keys
}

pub fn uncommitted_warning_excluding(
    repo_path: Option<&str>,
    exclude_paths: &[PathBuf],
) -> GitUncommittedWarning {
    let exclude_keys = build_exclude_keys(exclude_paths);
    match inspect_status_inner(repo_path, &exclude_keys) {
        Ok(st) => GitUncommittedWarning {
            dirty: st.dirty,
            changed_files: st.changed_files,
            summary: st.summary,
        },
        Err(err) => GitUncommittedWarning {
            dirty: false,
            changed_files: 0,
            summary: format!("Git status unavailable: {err}"),
        },
    }
}

pub fn create_snapshot(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    note: Option<String>,
) -> WpResult<GitSnapshotDto> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let repo_str = project.local_path.as_deref().ok_or_else(|| {
        WpError::Validation(format!(
            "project '{}' has no local_path configured",
            project.slug
        ))
    })?;
    let status = inspect_status(Some(repo_str))?;
    if !status.is_git_repo {
        return Err(WpError::Git(format!(
            "path '{repo_str}' is not a git repository"
        )));
    }

    insert_snapshot_row(conn, &project.id, repo_str, &status, None, None, note)
}

pub fn create_wip_snapshot(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    req: CreateWipRequest,
) -> WpResult<GitWipResponse> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let repo_str = project.local_path.as_deref().ok_or_else(|| {
        WpError::Validation(format!(
            "project '{}' has no local_path configured",
            project.slug
        ))
    })?;
    let repo_path = Path::new(repo_str);
    let status = inspect_status(Some(repo_str))?;
    if !status.is_git_repo {
        return Err(WpError::Git(format!(
            "path '{repo_str}' is not a git repository"
        )));
    }

    let tmp_dir = data_root.join("tmp");
    std::fs::create_dir_all(&tmp_dir)?;
    let wip_uuid = Uuid::new_v4().to_string();
    let short_id = &wip_uuid[..8];
    let temp_idx = tmp_dir.join(format!("wip-{wip_uuid}.idx"));
    let _guard = TempIndexGuard(temp_idx.clone());

    let (ok_add, _, err_add) = run_git_bytes(
        repo_path,
        &["add", "-A"],
        Some(("GIT_INDEX_FILE", &temp_idx)),
    )?;
    if !ok_add {
        return Err(WpError::Git(format!("git add -A failed: {err_add}")));
    }

    let (ok_tree, tree_out, err_tree) = run_git_bytes(
        repo_path,
        &["write-tree"],
        Some(("GIT_INDEX_FILE", &temp_idx)),
    )?;
    if !ok_tree {
        return Err(WpError::Git(format!("git write-tree failed: {err_tree}")));
    }
    let tree_oid = String::from_utf8_lossy(&tree_out).trim().to_string();
    if tree_oid.is_empty() {
        return Err(WpError::Git(
            "git write-tree returned empty oid".to_string(),
        ));
    }

    let message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("wp-wip: {s}"))
        .unwrap_or_else(|| format!("wp-wip: snapshot for {}", project.slug));

    let mut commit_args: Vec<&str> = vec![
        "-c",
        "user.name=work-platform",
        "-c",
        "user.email=wp@localhost",
        "commit-tree",
        &tree_oid,
    ];
    let parent_oid = status.head_sha.clone();
    if let Some(ref parent) = parent_oid {
        commit_args.push("-p");
        commit_args.push(parent);
    }
    commit_args.push("-m");
    commit_args.push(&message);

    let (ok_commit, commit_out, err_commit) = run_git_bytes(repo_path, &commit_args, None)?;
    if !ok_commit {
        return Err(WpError::Git(format!(
            "git commit-tree failed: {err_commit}"
        )));
    }
    let wip_oid = String::from_utf8_lossy(&commit_out).trim().to_string();

    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let wip_ref = format!("refs/wp-wip/{stamp}_{short_id}");
    let (ok_ref, _, err_ref) = run_git_bytes(repo_path, &["update-ref", &wip_ref, &wip_oid], None)?;
    if !ok_ref {
        return Err(WpError::Git(format!("git update-ref failed: {err_ref}")));
    }

    let snapshot = insert_snapshot_row(
        conn,
        &project.id,
        repo_str,
        &status,
        Some(wip_ref.clone()),
        Some(wip_oid),
        Some(message),
    )?;

    Ok(GitWipResponse { wip_ref, snapshot })
}

pub fn rollback_to_wip(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    req: RollbackWipRequest,
) -> WpResult<GitWipRollbackResponse> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let repo_str = project.local_path.as_deref().ok_or_else(|| {
        WpError::Validation(format!(
            "project '{}' has no local_path configured",
            project.slug
        ))
    })?;
    let repo_path = Path::new(repo_str);
    if !is_inside_work_tree(repo_path)? {
        return Err(WpError::Git(format!(
            "path '{repo_str}' is not a git repository"
        )));
    }

    let (wip_ref, wip_oid) = match req
        .wip_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(explicit_ref) => {
            if !explicit_ref.starts_with("refs/wp-wip/") {
                return Err(WpError::Validation(
                    "wip_ref must start with 'refs/wp-wip/'".to_string(),
                ));
            }
            let (ok, out, err) =
                run_git_bytes(repo_path, &["rev-parse", "--verify", explicit_ref], None)?;
            if !ok {
                return Err(WpError::NotFound(format!(
                    "WIP ref '{explicit_ref}' not found: {err}"
                )));
            }
            (
                explicit_ref.to_string(),
                String::from_utf8_lossy(&out).trim().to_string(),
            )
        }
        None => {
            let found: Option<(String, String)> = conn
                .query_row(
                    "SELECT wip_ref, wip_oid FROM git_snapshots
                     WHERE project_id = ?1 AND wip_ref IS NOT NULL AND wip_oid IS NOT NULL
                     ORDER BY created_at DESC, id DESC LIMIT 1",
                    [&project.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            found.ok_or_else(|| {
                WpError::NotFound(format!(
                    "no WIP snapshot found for project '{}'",
                    project.slug
                ))
            })?
        }
    };

    let (ok_tree, tree_out, err_tree) = run_git_bytes(
        repo_path,
        &["ls-tree", "-r", "-z", "--name-only", &wip_oid],
        None,
    )?;
    if !ok_tree {
        return Err(WpError::Git(format!("git ls-tree failed: {err_tree}")));
    }
    let wip_tree_empty = tree_out.iter().all(|&b| b == 0);

    if wip_tree_empty {
        let (ok_idx, idx_out, err_idx) = run_git_bytes(repo_path, &["ls-files", "-z"], None)?;
        if !ok_idx {
            return Err(WpError::Git(format!("git ls-files failed: {err_idx}")));
        }
        let index_empty = idx_out.iter().all(|&b| b == 0);
        if !index_empty {
            let (ok_rm, _, err_rm) = run_git_bytes(
                repo_path,
                &["rm", "-r", "-f", "--ignore-unmatch", "--", "."],
                None,
            )?;
            if !ok_rm {
                return Err(WpError::Git(format!(
                    "git rm for empty WIP rollback failed: {err_rm}"
                )));
            }
        }
    } else {
        let source_arg = format!("--source={wip_oid}");
        let (ok_res, _, err_res) = run_git_bytes(
            repo_path,
            &["restore", &source_arg, "--staged", "--worktree", "--", "."],
            None,
        )?;
        if !ok_res {
            return Err(WpError::Git(format!(
                "git restore from WIP failed: {err_res}"
            )));
        }
    }

    if req.clean_extra_untracked {
        clean_extra_untracked_files(repo_path, &wip_oid)?;
    }

    let status = inspect_status(Some(repo_str))?;
    Ok(GitWipRollbackResponse {
        restored_ref: wip_ref,
        status,
    })
}

pub fn rollback_to_head(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
) -> WpResult<GitWipRollbackResponse> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let repo_str = project.local_path.as_deref().ok_or_else(|| {
        WpError::Validation(format!(
            "project '{}' has no local_path configured",
            project.slug
        ))
    })?;
    let repo_path = Path::new(repo_str);
    if !is_inside_work_tree(repo_path)? {
        return Err(WpError::Git(format!(
            "path '{repo_str}' is not a git repository"
        )));
    }
    if head_oid(repo_path).is_none() {
        return Err(WpError::Git(
            "cannot rollback to HEAD on an unborn repository; use a WIP snapshot instead"
                .to_string(),
        ));
    }

    let (ok_res, _, err_res) = run_git_bytes(
        repo_path,
        &[
            "restore",
            "--source=HEAD",
            "--staged",
            "--worktree",
            "--",
            ".",
        ],
        None,
    )?;
    if !ok_res {
        return Err(WpError::Git(format!(
            "git restore to HEAD failed: {err_res}"
        )));
    }
    let (ok_clean, _, err_clean) = run_git_bytes(repo_path, &["clean", "-fd"], None)?;
    if !ok_clean {
        return Err(WpError::Git(format!("git clean -fd failed: {err_clean}")));
    }

    let status = inspect_status(Some(repo_str))?;
    Ok(GitWipRollbackResponse {
        restored_ref: "HEAD".to_string(),
        status,
    })
}

fn clean_extra_untracked_files(repo_path: &Path, wip_oid: &str) -> WpResult<()> {
    let (ok_tree, tree_out, err_tree) = run_git_bytes(
        repo_path,
        &["ls-tree", "-r", "-z", "--name-only", wip_oid],
        None,
    )?;
    if !ok_tree {
        return Err(WpError::Git(format!("git ls-tree failed: {err_tree}")));
    }
    let wip_files: HashSet<String> = tree_out
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();

    let (ok_oth, oth_out, err_oth) = run_git_bytes(
        repo_path,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        None,
    )?;
    if !ok_oth {
        return Err(WpError::Git(format!("git ls-files failed: {err_oth}")));
    }
    for rel_bytes in oth_out.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let rel = String::from_utf8_lossy(rel_bytes).into_owned();
        if !wip_files.contains(&rel) {
            let target = repo_path.join(&rel);
            if target.is_file() {
                let _ = std::fs::remove_file(&target);
            } else if target.is_dir() {
                let _ = std::fs::remove_dir_all(&target);
            }
        }
    }
    Ok(())
}

fn insert_snapshot_row(
    conn: &Connection,
    project_id: &str,
    repo_path: &str,
    status: &GitStatusDto,
    wip_ref: Option<String>,
    wip_oid: Option<String>,
    note: Option<String>,
) -> WpResult<GitSnapshotDto> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let insertions: u32 = status.files.iter().filter_map(|f| f.insertions).sum();
    let deletions: u32 = status.files.iter().filter_map(|f| f.deletions).sum();
    let files_json = serde_json::to_string(&status.files)?;

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        conn.execute(
            "INSERT INTO git_snapshots (
                id, project_id, repo_path, head_oid, branch, dirty,
                changed_files_count, untracked_count, insertions, deletions,
                summary, files_json, wip_ref, wip_oid, note, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                id,
                project_id,
                repo_path,
                status.head_sha,
                status.branch,
                if status.dirty { 1 } else { 0 },
                status.changed_files as i64,
                status.untracked as i64,
                insertions as i64,
                deletions as i64,
                status.summary,
                files_json,
                wip_ref,
                wip_oid,
                note,
                now,
            ],
        )?;
        conn.execute(
            "UPDATE projects SET last_activity_at = ?1, updated_at = ?1 WHERE id = ?2",
            params![now, project_id],
        )?;
        Ok(())
    })();

    match res {
        Ok(()) => conn.execute_batch("COMMIT;")?,
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(err);
        }
    }

    Ok(GitSnapshotDto {
        id,
        project_id: project_id.to_string(),
        branch: status.branch.clone(),
        head_sha: status.head_sha.clone(),
        dirty: status.dirty,
        changed_files: status.changed_files,
        insertions,
        deletions,
        summary: status.summary.clone(),
        wip_ref,
        created_at: now,
    })
}

type NumstatMap = std::collections::HashMap<String, (Option<u32>, Option<u32>)>;

fn collect_numstat(repo_path: &Path, has_head: bool) -> WpResult<NumstatMap> {
    let mut map = std::collections::HashMap::new();
    let mut merge_from = |args: &[&str]| {
        if let Ok((true, out, _)) = run_git_bytes(repo_path, args, None) {
            let parts: Vec<&[u8]> = out.split(|&b| b == 0).collect();
            let mut idx = 0usize;
            while idx < parts.len() {
                let rec = parts[idx];
                idx += 1;
                if rec.is_empty() {
                    continue;
                }
                let s = String::from_utf8_lossy(rec);
                let mut cols = s.splitn(3, '\t');
                let ins = cols.next().and_then(|v| v.parse::<u32>().ok());
                let del = cols.next().and_then(|v| v.parse::<u32>().ok());
                if let Some(p) = cols.next() {
                    let path_str = if p.is_empty() {
                        // Rename format in -z: <ins>\t<del>\t\0<orig>\0<new>\0
                        let _orig = parts.get(idx);
                        let new_p = parts
                            .get(idx + 1)
                            .map(|b| String::from_utf8_lossy(b).into_owned());
                        idx += 2;
                        new_p.unwrap_or_default()
                    } else {
                        p.to_string()
                    };
                    if !path_str.is_empty() {
                        let entry = map.entry(path_str).or_insert((None, None));
                        entry.0 = match (entry.0, ins) {
                            (Some(a), Some(b)) => Some(a + b),
                            (Some(a), None) => Some(a),
                            (None, b) => b,
                        };
                        entry.1 = match (entry.1, del) {
                            (Some(a), Some(b)) => Some(a + b),
                            (Some(a), None) => Some(a),
                            (None, b) => b,
                        };
                    }
                }
            }
        }
    };

    if has_head {
        merge_from(&["diff", "--numstat", "-z", "HEAD"]);
    } else {
        merge_from(&["diff", "--cached", "--numstat", "-z"]);
        merge_from(&["diff", "--numstat", "-z"]);
    }
    Ok(map)
}

fn derive_status_code(x: char, y: char) -> String {
    let ch = if y != '.' { y } else { x };
    match ch {
        'M' => "M".to_string(),
        'A' => "A".to_string(),
        'D' => "D".to_string(),
        'R' => "R".to_string(),
        'C' => "C".to_string(),
        _ => "M".to_string(),
    }
}

fn empty_non_git_status(summary: &str) -> GitStatusDto {
    GitStatusDto {
        is_git_repo: false,
        branch: None,
        head_sha: None,
        dirty: false,
        changed_files: 0,
        staged: 0,
        unstaged: 0,
        untracked: 0,
        summary: summary.to_string(),
        files: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_git_command_wrapper_runs_cleanly_without_console_window() {
        #[cfg(windows)]
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);

        let mut cmd = git_cmd(Path::new("."));
        cmd.arg("--version");
        let output = cmd.output().expect("git --version should run cleanly");
        assert!(
            output.status.success(),
            "git --version failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.to_ascii_lowercase().contains("git version"),
            "unexpected git --version output: {stdout}"
        );
    }
}
