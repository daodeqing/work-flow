use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::ResolvedClientRoots;
use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::intelligence::{
    AdvisorContextBundleDto, AdvisorConversationDto, AdvisorMessageDto, AdvisorReportDto,
    AppendAdvisorMessageRequest, BuildAdvisorContextRequest, CreateAdvisorConversationRequest,
    CreateAdvisorReportRequest, ErrorTriageRequest, EvidenceCapsuleDto, GitWorktreeItemDto,
    PatchAdvisorReportRequest, PortfolioBriefDto, PreShipCheckItemDto, ProjectAdvisorBriefDto,
    ProjectHygieneItemDto, ProjectModelUsageItemDto, ProjectStoryEventDto, StalledDecisionCardDto,
    TaskRouteRequest, WipHealthDto,
};
use crate::dto::mcp::{GetWorkflowBriefInput, GetWorkflowBriefOutput};
use crate::dto::progress::MilestoneStatus;
use crate::dto::projects::{ListProjectsQuery, ProjectDto};
use crate::error::{WpError, WpResult};
use crate::friction::{distill_friction_patterns, recommend_task_route, triage_error};
use crate::git::{configure_background_command, inspect_status, run_git_bytes};
use crate::github::get_cached_github_repo_snapshot;
use crate::habits::{
    compute_workflow_habits_readonly, compute_workflow_habits_readonly_with_cache,
    list_experience_cards, list_work_modes, load_session_intel_rows, ProjectPathMatcher,
    SessionIntelRow,
};
use crate::handoffs::list_recent_handoffs;
use crate::ideas::list_ideas;
use crate::instruction_audit::audit_instructions;
use crate::progress::list_project_milestones_by_id;
use crate::projects::{list_projects_raw, normalize_path_key, resolve_project};
use crate::retro::generate_weekly_retro;
use crate::sessions::truncate_chars;
use crate::skill_intel::{compute_skill_audit_overview, compute_skill_audit_overview_with_cache};
use crate::skill_workbench::scan_workbench_skills_for_audit;

const GIT_READONLY_TIMEOUT: Duration = Duration::from_millis(1200);
const GIT_READONLY_MAX_STDOUT_BYTES: usize = 256 * 1024;
const VALID_ADVISOR_SECTIONS: [&str; 6] = [
    "projects",
    "sessions",
    "habits",
    "skills",
    "instructions",
    "experiences",
];

fn run_git_readonly_timeout(repo_path: &Path, args: &[&str], timeout: Duration) -> Option<Vec<u8>> {
    if !repo_path.is_dir() {
        return None;
    }
    let mut cmd = Command::new("git");
    configure_background_command(&mut cmd);
    cmd.arg("--no-optional-locks")
        .arg("-C")
        .arg(repo_path)
        .arg("-c")
        .arg("core.quotePath=false")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = stdout;
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out.len() < GIT_READONLY_MAX_STDOUT_BYTES {
                        let take = n.min(GIT_READONLY_MAX_STDOUT_BYTES - out.len());
                        out.extend_from_slice(&buf[..take]);
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(out);
    });

    match rx.recv_timeout(timeout) {
        Ok(bytes) => {
            let deadline = Instant::now() + Duration::from_millis(200);
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        return if status.success() { Some(bytes) } else { None };
                    }
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            return None;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                }
            }
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// Strictly read-only, timeout-safe recent git commits helper (`git log -n <limit>`).
pub fn recent_git_commits(local_path: &Path, limit: usize) -> Vec<String> {
    if limit == 0 || !local_path.is_dir() {
        return Vec::new();
    }
    let limit_arg = limit.min(50).to_string();
    let Some(stdout) = run_git_readonly_timeout(
        local_path,
        &[
            "log",
            "-n",
            &limit_arg,
            "--pretty=format:%h %ad %s",
            "--date=short",
        ],
        GIT_READONLY_TIMEOUT,
    ) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(limit)
        .map(|l| truncate_chars(l, 140))
        .collect()
}

/// Strictly read-only, timeout-safe dirty files sample (`git status --porcelain`).
pub fn recent_dirty_files(local_path: &Path, limit: usize) -> Vec<String> {
    if limit == 0 || !local_path.is_dir() {
        return Vec::new();
    }
    let Some(stdout) =
        run_git_readonly_timeout(local_path, &["status", "--porcelain"], GIT_READONLY_TIMEOUT)
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&stdout);
    let mut out = Vec::with_capacity(limit.min(32));
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let formatted = if line.len() >= 4 && line.is_char_boundary(2) && line.is_char_boundary(3) {
            let status = line[..2].trim();
            let path = line[3..].trim();
            if status.is_empty() {
                truncate_chars(path, 96)
            } else {
                format!("{status} {}", truncate_chars(path, 96))
            }
        } else {
            truncate_chars(line.trim(), 96)
        };
        out.push(formatted);
        if out.len() >= limit {
            break;
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
struct FastGitSnapshot {
    is_git_repo: bool,
    branch: Option<String>,
    dirty: bool,
    changed_files: usize,
    dirty_files: Vec<String>,
    unpushed_commits: u32,
    recent_commits: Vec<String>,
}

fn compact_porcelain_v2_xy(xy: &str) -> String {
    let cleaned: String = xy.chars().filter(|&c| c != '.').collect();
    if cleaned.is_empty() {
        "M".to_string()
    } else {
        cleaned
    }
}

fn parse_porcelain_v2_snapshot(raw: &[u8], dirty_limit: usize) -> FastGitSnapshot {
    let text = String::from_utf8_lossy(raw);
    let mut snap = FastGitSnapshot {
        is_git_repo: true,
        ..Default::default()
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            let b = rest.trim();
            if !b.is_empty() && b != "(detached)" {
                snap.branch = Some(b.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for tok in rest.split_whitespace() {
                if let Some(ahead_str) = tok.strip_prefix('+') {
                    if let Ok(n) = ahead_str.parse::<u32>() {
                        snap.unpushed_commits = n;
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("1 ") {
            snap.changed_files += 1;
            if snap.dirty_files.len() < dirty_limit {
                let parts: Vec<&str> = rest.splitn(8, ' ').collect();
                if parts.len() == 8 {
                    let xy = compact_porcelain_v2_xy(parts[0]);
                    snap.dirty_files
                        .push(format!("{xy} {}", truncate_chars(parts[7].trim(), 96)));
                }
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            snap.changed_files += 1;
            if snap.dirty_files.len() < dirty_limit {
                let parts: Vec<&str> = rest.splitn(9, ' ').collect();
                if parts.len() == 9 {
                    let path_part = parts[8].split('\t').next().unwrap_or(parts[8]).trim();
                    snap.dirty_files
                        .push(format!("R {}", truncate_chars(path_part, 96)));
                }
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            snap.changed_files += 1;
            if snap.dirty_files.len() < dirty_limit {
                let parts: Vec<&str> = rest.splitn(10, ' ').collect();
                if parts.len() == 10 {
                    snap.dirty_files
                        .push(format!("U {}", truncate_chars(parts[9].trim(), 96)));
                }
            }
        } else if let Some(rest) = line.strip_prefix("? ") {
            snap.changed_files += 1;
            if snap.dirty_files.len() < dirty_limit {
                snap.dirty_files
                    .push(format!("?? {}", truncate_chars(rest.trim(), 96)));
            }
        }
    }
    snap.dirty = snap.changed_files > 0;
    snap
}

fn inspect_fast_git_snapshot(
    local_path: &Path,
    commit_limit: usize,
    dirty_limit: usize,
) -> FastGitSnapshot {
    if !local_path.is_dir() {
        return FastGitSnapshot::default();
    }
    let mut snap = match run_git_readonly_timeout(
        local_path,
        &["status", "--porcelain=v2", "--branch"],
        GIT_READONLY_TIMEOUT,
    ) {
        Some(stdout) => parse_porcelain_v2_snapshot(&stdout, dirty_limit),
        None => {
            // Fallback for older git or unusual repo setups
            let dirty_files = recent_dirty_files(local_path, dirty_limit);
            let commits = recent_git_commits(local_path, commit_limit);
            if dirty_files.is_empty() && commits.is_empty() {
                return FastGitSnapshot::default();
            }
            return FastGitSnapshot {
                is_git_repo: true,
                branch: None,
                dirty: !dirty_files.is_empty(),
                changed_files: dirty_files.len(),
                dirty_files,
                unpushed_commits: 0,
                recent_commits: commits,
            };
        }
    };
    if snap.is_git_repo && commit_limit > 0 {
        snap.recent_commits = recent_git_commits(local_path, commit_limit);
    }
    snap
}

fn collect_fast_git_snapshots(
    projects: &[ProjectDto],
    commit_limit: usize,
    dirty_limit: usize,
) -> HashMap<String, FastGitSnapshot> {
    let jobs: Vec<(String, PathBuf)> = projects
        .iter()
        .filter_map(|p| {
            let raw = p.local_path.as_deref()?.trim();
            if raw.is_empty() {
                return None;
            }
            let pb = PathBuf::from(raw);
            if pb.is_dir() {
                Some((p.id.clone(), pb))
            } else {
                None
            }
        })
        .collect();

    if jobs.is_empty() {
        return HashMap::new();
    }

    let worker_count = jobs.len().min(8);
    let queue = Mutex::new(jobs);
    let results = Mutex::new(HashMap::new());

    std::thread::scope(|s| {
        for _ in 0..worker_count {
            let q = &queue;
            let res = &results;
            s.spawn(move || loop {
                let next = {
                    let mut guard = q.lock().unwrap_or_else(|e| e.into_inner());
                    guard.pop()
                };
                let Some((proj_id, path)) = next else {
                    break;
                };
                let snap = inspect_fast_git_snapshot(&path, commit_limit, dirty_limit);
                let mut map = res.lock().unwrap_or_else(|e| e.into_inner());
                map.insert(proj_id, snap);
            });
        }
    });

    results.into_inner().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone)]
pub(crate) struct ProjectSessionDigest {
    pub title: String,
    pub client: ClientSource,
    pub primary_model: Option<String>,
    pub updated_at: Option<String>,
    pub message_count: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WorkspaceSessionSummary {
    pub recent_by_project: HashMap<String, Vec<ProjectSessionDigest>>,
    pub total_sessions_by_project: HashMap<String, u32>,
    pub total_sessions_indexed: u32,
    pub unimported_workspaces_count: usize,
    pub unimported_workspace_samples: Vec<String>,
}

/// Fast metadata-only SQLite query fetching recent session digests per scoped project
/// using covering index `idx_sessions_workspace_stats` + UNIQUE `source_path` point lookups,
/// NEVER scanning full `body_text` overflow chains.
pub(crate) fn query_project_session_digests(
    conn: &Connection,
    all_projects: &[ProjectDto],
    scoped_project_ids: &HashSet<String>,
    per_project_limit: usize,
) -> WpResult<WorkspaceSessionSummary> {
    let mut matcher = ProjectPathMatcher::new(all_projects);
    let mut total_sessions_indexed = 0u32;
    let mut total_sessions_by_project: HashMap<String, u32> = HashMap::new();
    let mut candidates_by_project: HashMap<String, Vec<(String, i64, String, ClientSource)>> =
        HashMap::new();
    let mut unmatched_workspaces: HashMap<String, (String, u32)> = HashMap::new();

    // Uses COVERING INDEX idx_sessions_workspace_stats — zero body_text reads.
    let mut stmt = conn.prepare(
        "SELECT client, workspace_path, session_updated_at, source_mtime, source_path
         FROM sessions",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;

    for row in rows {
        let (client_str, workspace_path, updated_at, source_mtime, source_path) = row?;
        total_sessions_indexed += 1;
        let client = ClientSource::from_db_str(&client_str).unwrap_or(ClientSource::Manual);
        if let Some(proj) = matcher.match_workspace(workspace_path.as_deref()) {
            *total_sessions_by_project
                .entry(proj.id.clone())
                .or_insert(0) += 1;
            if scoped_project_ids.contains(&proj.id) && per_project_limit > 0 {
                candidates_by_project
                    .entry(proj.id.clone())
                    .or_default()
                    .push((
                        updated_at.unwrap_or_default(),
                        source_mtime,
                        source_path,
                        client,
                    ));
            }
        } else if let Some(raw_ws) = workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let key = normalize_path_key(raw_ws);
            if !key.is_empty() {
                let entry = unmatched_workspaces
                    .entry(key)
                    .or_insert_with(|| (raw_ws.to_string(), 0));
                entry.1 += 1;
            }
        }
    }

    let mut unmatched_ranked: Vec<(String, u32)> = unmatched_workspaces.into_values().collect();
    unmatched_ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut unimported_workspaces_count = 0usize;
    let mut unimported_workspace_samples = Vec::new();
    for (ws_path, cnt) in unmatched_ranked.into_iter().take(32) {
        if Path::new(&ws_path).is_dir() {
            unimported_workspaces_count += 1;
            if unimported_workspace_samples.len() < 4 {
                let name = Path::new(&ws_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&ws_path);
                unimported_workspace_samples.push(format!("{name} ({cnt})"));
            }
        }
    }

    let mut detail_stmt = conn.prepare(
        "SELECT title, primary_model, COALESCE(session_updated_at, indexed_at), message_count
         FROM sessions
         WHERE source_path = ?1",
    )?;

    let mut recent_by_project: HashMap<String, Vec<ProjectSessionDigest>> =
        HashMap::with_capacity(candidates_by_project.len());
    for (proj_id, mut cands) in candidates_by_project {
        cands.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        cands.truncate(per_project_limit);
        let mut digests = Vec::with_capacity(cands.len());
        for (_ts, _mtime, src_path, client) in cands {
            if let Some((title, primary_model, updated_at, msg_cnt)) = detail_stmt
                .query_row([&src_path], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .optional()?
            {
                let clean_title = if title.trim().is_empty() {
                    "Untitled session".to_string()
                } else {
                    truncate_chars(title.trim(), 96)
                };
                digests.push(ProjectSessionDigest {
                    title: clean_title,
                    client,
                    primary_model: primary_model
                        .map(|m| m.trim().to_string())
                        .filter(|m| !m.is_empty()),
                    updated_at,
                    message_count: msg_cnt.max(0) as u32,
                });
            }
        }
        recent_by_project.insert(proj_id, digests);
    }

    Ok(WorkspaceSessionSummary {
        recent_by_project,
        total_sessions_by_project,
        total_sessions_indexed,
        unimported_workspaces_count,
        unimported_workspace_samples,
    })
}

#[derive(Debug, Clone, Copy)]
struct DepthLimits {
    max_chars: usize,
    max_projects_detail: usize,
    commits_per_project: usize,
    dirty_files_per_project: usize,
    sessions_per_project: usize,
    milestones_per_project: usize,
    handoff_chars: usize,
    top_skills: usize,
    experiences: usize,
    matrix_rows: usize,
    hygiene_rows: usize,
    compact_layout: bool,
}

impl DepthLimits {
    fn for_mode(mode: &str) -> Self {
        match mode {
            "deep" => Self {
                max_chars: 64_000,
                max_projects_detail: 50,
                commits_per_project: 5,
                dirty_files_per_project: 10,
                sessions_per_project: 5,
                milestones_per_project: 8,
                handoff_chars: 480,
                top_skills: 24,
                experiences: 16,
                matrix_rows: 24,
                hygiene_rows: 24,
                compact_layout: false,
            },
            "standard" => Self {
                max_chars: 24_000,
                max_projects_detail: 20,
                commits_per_project: 4,
                dirty_files_per_project: 6,
                sessions_per_project: 3,
                milestones_per_project: 5,
                handoff_chars: 260,
                top_skills: 12,
                experiences: 8,
                matrix_rows: 12,
                hygiene_rows: 12,
                compact_layout: false,
            },
            _ => Self {
                max_chars: 8_000,
                max_projects_detail: 8,
                commits_per_project: 3,
                dirty_files_per_project: 3,
                sessions_per_project: 2,
                milestones_per_project: 3,
                handoff_chars: 140,
                top_skills: 6,
                experiences: 4,
                matrix_rows: 6,
                hygiene_rows: 6,
                compact_layout: true,
            },
        }
    }
}

struct SectionFilter {
    normalized: Vec<String>,
    set: HashSet<String>,
}

impl SectionFilter {
    fn from_request(raw: &[String]) -> Self {
        let mut uniq = BTreeSet::new();
        for item in raw {
            let norm = item.trim().to_ascii_lowercase();
            if VALID_ADVISOR_SECTIONS.contains(&norm.as_str()) {
                uniq.insert(norm);
            }
        }
        let normalized: Vec<String> = uniq.into_iter().collect();
        let set: HashSet<String> = normalized.iter().cloned().collect();
        Self { normalized, set }
    }

    fn is_filtered(&self) -> bool {
        !self.set.is_empty()
    }

    fn has(&self, key: &str) -> bool {
        if !self.is_filtered() {
            true
        } else {
            self.set.contains(key)
        }
    }
}

fn short_date(ts: Option<&str>) -> &str {
    ts.and_then(|s| s.trim().get(..10))
        .filter(|d| d.is_ascii() && d.len() == 10)
        .unwrap_or("recent")
}

fn project_status_rank(status: ProjectStatus) -> u8 {
    match status {
        ProjectStatus::InProgress => 0,
        ProjectStatus::Paused => 1,
        ProjectStatus::Incubating => 2,
        ProjectStatus::Completed => 3,
        ProjectStatus::Archived => 4,
    }
}

fn sort_projects_for_advisor(projects: &mut [ProjectDto]) {
    projects.sort_by(|a, b| {
        project_status_rank(a.status)
            .cmp(&project_status_rank(b.status))
            .then_with(|| b.last_activity_at.cmp(&a.last_activity_at))
            .then_with(|| a.slug.cmp(&b.slug))
    });
}

fn collect_existing_scope_paths(projects: &[ProjectDto]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for p in projects {
        let Some(raw) = p
            .local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !Path::new(raw).is_dir() {
            continue;
        }
        let key = normalize_path_key(raw);
        if !key.is_empty() && seen.insert(key) {
            out.push(raw.to_string());
        }
    }
    out
}

struct ScopedProjectInsight {
    project: ProjectDto,
    git: FastGitSnapshot,
    completion_pct: u8,
    stage_label: String,
    pending_milestones: Vec<String>,
    latest_handoff_summary: Option<String>,
    latest_next_action: Option<String>,
    open_prs_count: u32,
    failed_ci_count: u32,
    next_step: String,
    total_sessions: u32,
    recent_sessions: Vec<ProjectSessionDigest>,
}

fn gather_scoped_project_insights(
    conn: &Connection,
    scoped_projects: &[ProjectDto],
    git_map: &HashMap<String, FastGitSnapshot>,
    session_summary: &WorkspaceSessionSummary,
) -> WpResult<Vec<ScopedProjectInsight>> {
    let mut insights = Vec::with_capacity(scoped_projects.len());
    for proj in scoped_projects {
        let git = git_map.get(&proj.id).cloned().unwrap_or_default();
        let milestones = list_project_milestones_by_id(conn, &proj.id)?;
        let done_ms = milestones
            .iter()
            .filter(|m| m.status == MilestoneStatus::Done)
            .count();
        let pending_milestones: Vec<String> = milestones
            .iter()
            .filter(|m| m.status != MilestoneStatus::Done)
            .map(|m| m.title.clone())
            .collect();
        let completion_pct: u8 = if !milestones.is_empty() {
            ((done_ms as f64 / milestones.len() as f64) * 100.0).round() as u8
        } else {
            match proj.status {
                ProjectStatus::Completed => 100,
                ProjectStatus::InProgress => 50,
                ProjectStatus::Paused => 35,
                ProjectStatus::Incubating => 15,
                ProjectStatus::Archived => 100,
            }
        };
        let stage_label = match completion_pct {
            100 => "Shipped",
            70..=99 => "Finalizing",
            35..=69 => "Building",
            _ => "Scoping",
        }
        .to_string();

        let handoffs = list_recent_handoffs(conn, &proj.id, 1)?;
        let latest_handoff = handoffs.first();
        let latest_handoff_summary = latest_handoff
            .and_then(|h| {
                let joined = h
                    .summary_lines
                    .iter()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" / ");
                if joined.is_empty() {
                    None
                } else {
                    Some(joined)
                }
            })
            .or_else(|| {
                proj.latest_handoff_summary
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            });
        let latest_next_action = latest_handoff
            .and_then(|h| {
                h.next_action
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .or_else(|| {
                proj.next_action
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            });

        let gh_snap = proj
            .github_repo
            .as_deref()
            .and_then(|slug| get_cached_github_repo_snapshot(conn, slug).ok().flatten());
        let open_prs_count = gh_snap
            .as_ref()
            .map(|g| g.open_prs_count as u32)
            .unwrap_or(0);
        let failed_ci_count = gh_snap
            .as_ref()
            .map(|g| {
                g.ci_runs
                    .iter()
                    .filter(|r| r.conclusion.as_deref() == Some("failure"))
                    .count() as u32
            })
            .unwrap_or(0);

        let next_step = if failed_ci_count > 0 {
            format!("Fix {failed_ci_count} failing CI run(s)")
        } else if git.dirty {
            format!("Review/commit {} dirty file(s)", git.changed_files)
        } else if git.unpushed_commits > 0 {
            format!("Push {} unpushed commit(s)", git.unpushed_commits)
        } else if let Some(ms) = pending_milestones.first() {
            format!("Complete milestone: {}", truncate_chars(ms, 80))
        } else if let Some(ref na) = latest_next_action {
            truncate_chars(na, 100)
        } else {
            "Confirm next milestone and run verification".to_string()
        };

        let total_sessions = session_summary
            .total_sessions_by_project
            .get(&proj.id)
            .copied()
            .unwrap_or(0);
        let recent_sessions = session_summary
            .recent_by_project
            .get(&proj.id)
            .cloned()
            .unwrap_or_default();

        insights.push(ScopedProjectInsight {
            project: proj.clone(),
            git,
            completion_pct,
            stage_label,
            pending_milestones,
            latest_handoff_summary,
            latest_next_action,
            open_prs_count,
            failed_ci_count,
            next_step,
            total_sessions,
            recent_sessions,
        });
    }
    Ok(insights)
}

fn render_project_insight_block(
    ins: &ScopedProjectInsight,
    limits: DepthLimits,
    include_sessions: bool,
) -> String {
    let p = &ins.project;
    let path_display = p
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("`{s}`"))
        .unwrap_or_else(|| "(no local path)".to_string());

    let git_summary = if ins.git.is_git_repo {
        let br = ins.git.branch.as_deref().unwrap_or("detached");
        let dirty_txt = if ins.git.dirty {
            format!("{} dirty", ins.git.changed_files)
        } else {
            "clean".to_string()
        };
        let mut extras = Vec::new();
        if ins.git.unpushed_commits > 0 {
            extras.push(format!("{} unpushed", ins.git.unpushed_commits));
        }
        if ins.open_prs_count > 0 {
            extras.push(format!("{} open PR", ins.open_prs_count));
        }
        if ins.failed_ci_count > 0 {
            extras.push(format!("{} failed CI", ins.failed_ci_count));
        }
        if extras.is_empty() {
            format!("branch `{br}` · {dirty_txt}")
        } else {
            format!("branch `{br}` · {dirty_txt} · {}", extras.join(" · "))
        }
    } else {
        "non-git / path unavailable".to_string()
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "#### {} (`{}`) — {} · {}% ({}) · stale {}d",
        p.name,
        p.slug,
        p.status.as_str(),
        ins.completion_pct,
        ins.stage_label,
        p.stale_days
    ));
    lines.push(format!("- Path: {path_display} | Git: {git_summary}"));

    if !ins.git.dirty_files.is_empty() {
        let sample = ins
            .git
            .dirty_files
            .iter()
            .take(limits.dirty_files_per_project)
            .map(|f| format!("`{f}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let suffix = if ins.git.changed_files > ins.git.dirty_files.len() {
            format!(
                " (+{} more)",
                ins.git.changed_files - ins.git.dirty_files.len()
            )
        } else {
            String::new()
        };
        lines.push(format!("- Dirty files: {sample}{suffix}"));
    }

    if !ins.git.recent_commits.is_empty() {
        if limits.compact_layout {
            let joined = ins
                .git
                .recent_commits
                .iter()
                .take(limits.commits_per_project)
                .map(|c| format!("`{}`", truncate_chars(c, 72)))
                .collect::<Vec<_>>()
                .join(" ; ");
            lines.push(format!("- Recent commits: {joined}"));
        } else {
            lines.push("- Recent commits:".to_string());
            for c in ins
                .git
                .recent_commits
                .iter()
                .take(limits.commits_per_project)
            {
                lines.push(format!("  - `{c}`"));
            }
        }
    }

    if !ins.pending_milestones.is_empty() {
        let ms = ins
            .pending_milestones
            .iter()
            .take(limits.milestones_per_project)
            .map(|m| truncate_chars(m, 72))
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("- Pending milestones: {ms}"));
    }

    if let Some(ref hs) = ins.latest_handoff_summary {
        let mut hline = format!("- Handoff: {}", truncate_chars(hs, limits.handoff_chars));
        if let Some(ref na) = ins.latest_next_action {
            hline.push_str(&format!(" | Next: {}", truncate_chars(na, 100)));
        }
        lines.push(hline);
    } else if let Some(ref na) = ins.latest_next_action {
        lines.push(format!("- Next action: {}", truncate_chars(na, 120)));
    }

    if include_sessions && !ins.recent_sessions.is_empty() {
        if limits.compact_layout {
            let joined = ins
                .recent_sessions
                .iter()
                .take(limits.sessions_per_project)
                .map(|s| {
                    let model = s.primary_model.as_deref().unwrap_or("auto");
                    format!(
                        "[{} · {} · {}] {}",
                        short_date(s.updated_at.as_deref()),
                        s.client.as_str(),
                        model,
                        truncate_chars(&s.title, 60)
                    )
                })
                .collect::<Vec<_>>()
                .join(" ; ");
            lines.push(format!(
                "- Recent AI sessions ({} total): {joined}",
                ins.total_sessions
            ));
        } else {
            lines.push(format!(
                "- Recent AI sessions ({} total):",
                ins.total_sessions
            ));
            for s in ins.recent_sessions.iter().take(limits.sessions_per_project) {
                let model = s.primary_model.as_deref().unwrap_or("auto");
                lines.push(format!(
                    "  - [{} · {} · {}] {} ({} msgs)",
                    short_date(s.updated_at.as_deref()),
                    s.client.as_str(),
                    model,
                    s.title,
                    s.message_count
                ));
            }
        }
    }

    lines.join("\n")
}

pub fn inspect_git_worktrees(repo_path: Option<&str>) -> Vec<GitWorktreeItemDto> {
    let Some(raw) = repo_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let root = Path::new(raw);
    if !root.is_dir() {
        return Vec::new();
    }
    let Ok((true, stdout, _)) = run_git_bytes(root, &["worktree", "list", "--porcelain"], None)
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&stdout);
    let root_key = normalize_path_key(raw);

    #[derive(Default)]
    struct RawWt {
        path: Option<String>,
        head: Option<String>,
        branch: Option<String>,
    }

    let mut entries: Vec<RawWt> = Vec::new();
    let mut cur = RawWt::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if cur.path.is_some() {
                entries.push(cur);
                cur = RawWt::default();
            }
            continue;
        }
        if let Some(p) = trimmed.strip_prefix("worktree ") {
            cur.path = Some(p.trim().to_string());
        } else if let Some(h) = trimmed.strip_prefix("HEAD ") {
            cur.head = Some(h.trim().chars().take(8).collect());
        } else if let Some(b) = trimmed.strip_prefix("branch ") {
            let short = b.trim().strip_prefix("refs/heads/").unwrap_or(b.trim());
            cur.branch = Some(short.to_string());
        }
    }
    if cur.path.is_some() {
        entries.push(cur);
    }

    let mut out = Vec::with_capacity(entries.len());
    for (idx, wt) in entries.into_iter().enumerate() {
        let Some(wt_path) = wt.path else { continue };
        let is_main = idx == 0 || normalize_path_key(&wt_path) == root_key;
        let (dirty, changed_files) = if Path::new(&wt_path).is_dir() {
            if let Ok((true, st_out, _)) =
                run_git_bytes(Path::new(&wt_path), &["status", "--porcelain"], None)
            {
                let cnt = String::from_utf8_lossy(&st_out)
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .count();
                (cnt > 0, cnt)
            } else {
                (false, 0)
            }
        } else {
            (false, 0)
        };
        out.push(GitWorktreeItemDto {
            path: wt_path,
            branch: wt.branch,
            head_short: wt.head,
            is_main,
            dirty,
            changed_files,
        });
    }
    out
}

fn count_unpushed_and_stash(repo_path: Option<&str>) -> (u32, u32) {
    let Some(raw) = repo_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return (0, 0);
    };
    let path = Path::new(raw);
    if !path.is_dir() {
        return (0, 0);
    }
    let unpushed = run_git_bytes(path, &["rev-list", "--count", "@{u}..HEAD"], None)
        .ok()
        .filter(|(ok, _, _)| *ok)
        .and_then(|(_, out, _)| String::from_utf8_lossy(&out).trim().parse::<u32>().ok())
        .unwrap_or(0);
    let stash = run_git_bytes(path, &["stash", "list"], None)
        .ok()
        .filter(|(ok, _, _)| *ok)
        .map(|(_, out, _)| {
            String::from_utf8_lossy(&out)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count() as u32
        })
        .unwrap_or(0);
    (unpushed, stash)
}

fn build_project_brief_inner(
    conn: &Connection,
    proj: &ProjectDto,
    all_sessions: &[crate::habits::SessionIntelRow],
    proj_matcher: &mut ProjectPathMatcher<'_>,
) -> WpResult<ProjectAdvisorBriefDto> {
    let git_st = inspect_status(proj.local_path.as_deref()).ok();
    let worktrees = inspect_git_worktrees(proj.local_path.as_deref());
    let (unpushed_commits, stash_count) = count_unpushed_and_stash(proj.local_path.as_deref());

    let milestones = list_project_milestones_by_id(conn, &proj.id)?;
    let done_ms = milestones
        .iter()
        .filter(|m| m.status == MilestoneStatus::Done)
        .count();
    let pending_milestones: Vec<String> = milestones
        .iter()
        .filter(|m| m.status != MilestoneStatus::Done)
        .map(|m| m.title.clone())
        .collect();

    let handoffs = list_recent_handoffs(conn, &proj.id, 3)?;
    let latest_handoff = handoffs.first();
    let latest_handoff_at = latest_handoff.map(|h| h.created_at.as_str());

    let mut proj_sessions = Vec::new();
    let mut client_counts: HashMap<ClientSource, u32> = HashMap::new();
    let mut model_acc: HashMap<String, (u32, u64, u64)> = HashMap::new();
    let mut silent_sessions = 0u32;

    for s in all_sessions {
        let matched = proj_matcher.match_workspace(s.workspace_path.as_deref());
        if matched.is_none_or(|m| m.id != proj.id) {
            continue;
        }
        *client_counts.entry(s.client).or_insert(0) += 1;
        if let Some(ts) = s.session_updated_at.as_deref() {
            if latest_handoff_at.is_none_or(|ha| ts > ha) {
                silent_sessions += 1;
            }
        }
        let mut s_models = s.models_map.clone();
        if s_models.is_empty() {
            if let Some(ref pm) = s.primary_model {
                s_models.insert(pm.clone(), u64::from(s.message_count.max(1)));
            }
        }
        let total_turns = s_models.values().sum::<u64>().max(1);
        for (m, turns) in &s_models {
            let tok = (s.token_estimate.saturating_mul(*turns)) / total_turns;
            let e = model_acc.entry(m.clone()).or_insert((0, 0, 0));
            e.0 += 1;
            e.1 = e.1.saturating_add(*turns);
            e.2 = e.2.saturating_add(tok);
        }
        proj_sessions.push(s);
    }

    let dominant_client = client_counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1))
        .map(|(c, _)| c)
        .or(proj.latest_client_source);

    let total_turns: u64 = model_acc.values().map(|v| v.1).sum::<u64>().max(1);
    let mut top_models: Vec<ProjectModelUsageItemDto> = model_acc
        .into_iter()
        .map(
            |(model, (sessions, turns, token_estimate))| ProjectModelUsageItemDto {
                model,
                sessions,
                turns,
                token_estimate,
                share_pct: ((turns as f64 / total_turns as f64) * 1000.0).round() / 10.0,
            },
        )
        .collect();
    top_models.sort_by(|a, b| {
        b.turns
            .cmp(&a.turns)
            .then_with(|| b.sessions.cmp(&a.sessions))
    });
    let dominant_model = top_models.first().map(|m| m.model.clone());
    top_models.truncate(5);

    let gh_snap = proj
        .github_repo
        .as_deref()
        .and_then(|slug| get_cached_github_repo_snapshot(conn, slug).ok().flatten());
    let open_prs_count = gh_snap
        .as_ref()
        .map(|g| g.open_prs_count as u32)
        .unwrap_or(0);
    let failed_ci_count = gh_snap
        .as_ref()
        .map(|g| {
            g.ci_runs
                .iter()
                .filter(|r| r.conclusion.as_deref() == Some("failure"))
                .count() as u32
        })
        .unwrap_or(0);

    let completion_pct: u8 = if !milestones.is_empty() {
        ((done_ms as f64 / milestones.len() as f64) * 100.0).round() as u8
    } else {
        match proj.status {
            ProjectStatus::Completed => 100,
            ProjectStatus::InProgress => 50,
            ProjectStatus::Paused => 35,
            ProjectStatus::Incubating => 15,
            ProjectStatus::Archived => 100,
        }
    };
    let stage_label = match completion_pct {
        100 => "Shipped",
        70..=99 => "Finalizing",
        35..=69 => "Building",
        _ => "Scoping",
    }
    .to_string();

    let linked_ideas_count = list_ideas(
        conn,
        crate::dto::ideas::ListIdeasQuery {
            project_id: Some(proj.id.clone()),
            ..Default::default()
        },
    )?
    .len() as u32;

    let git_dirty = git_st.as_ref().is_some_and(|g| g.dirty);
    let git_changed_files = git_st.as_ref().map(|g| g.changed_files).unwrap_or(0);
    let git_branch = git_st.as_ref().and_then(|g| g.branch.clone());

    let mut next_steps = Vec::new();
    if failed_ci_count > 0 {
        next_steps.push(format!(
            "Fix {failed_ci_count} failing CI run(s) before merging."
        ));
    }
    if git_dirty {
        next_steps.push(format!(
            "Review and commit/stash {git_changed_files} uncommitted file(s)."
        ));
    }
    if unpushed_commits > 0 {
        next_steps.push(format!(
            "Push {unpushed_commits} local commit(s) to upstream."
        ));
    }
    if let Some(first_ms) = pending_milestones.first() {
        next_steps.push(format!("Complete milestone: {first_ms}."));
    }
    if let Some(ref na) = proj.next_action {
        if !na.trim().is_empty() && next_steps.len() < 3 {
            next_steps.push(na.trim().to_string());
        }
    }
    if silent_sessions > 0 {
        next_steps.push(format!(
            "Record a handoff after {silent_sessions} recent session(s) since last handoff."
        ));
    }
    if next_steps.is_empty() {
        next_steps.push("Run verification suite and confirm next milestone.".to_string());
    }
    next_steps.truncate(4);

    let extra_wt_dirty = worktrees.iter().skip(1).filter(|w| w.dirty).count();
    let pre_ship_checks = vec![
        PreShipCheckItemDto {
            key: "git_clean".to_string(),
            label: "Working tree clean".to_string(),
            passed: !git_dirty && extra_wt_dirty == 0,
            detail: if git_dirty {
                format!("{git_changed_files} uncommitted changes")
            } else {
                "Clean".to_string()
            },
        },
        PreShipCheckItemDto {
            key: "git_pushed".to_string(),
            label: "Commits pushed".to_string(),
            passed: unpushed_commits == 0,
            detail: format!("{unpushed_commits} unpushed commit(s)"),
        },
        PreShipCheckItemDto {
            key: "ci_green".to_string(),
            label: "CI status".to_string(),
            passed: failed_ci_count == 0,
            detail: format!("{failed_ci_count} failed run(s)"),
        },
        PreShipCheckItemDto {
            key: "handoff_fresh".to_string(),
            label: "Handoff up to date".to_string(),
            passed: silent_sessions == 0,
            detail: format!("{silent_sessions} session(s) since handoff"),
        },
    ];

    let mut storyline: Vec<ProjectStoryEventDto> = Vec::new();
    for h in handoffs.iter().take(2) {
        storyline.push(ProjectStoryEventDto {
            timestamp: h.created_at.clone(),
            kind: "handoff".to_string(),
            title: h
                .summary_lines
                .first()
                .cloned()
                .unwrap_or_else(|| "Handoff recorded".to_string()),
            detail: h.next_action.clone(),
            client: Some(h.client_source),
        });
    }
    for s in proj_sessions.iter().take(3) {
        storyline.push(ProjectStoryEventDto {
            timestamp: s.session_updated_at.clone().unwrap_or_default(),
            kind: "session".to_string(),
            title: s.title.clone(),
            detail: s.primary_model.clone(),
            client: Some(s.client),
        });
    }
    storyline.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    storyline.truncate(6);

    let task_context_pack = format!(
        "Project: {} ({})\nBranch: {} | Dirty files: {} | Unpushed: {}\nPreferred model: {}\nNext steps:\n{}",
        proj.name,
        proj.slug,
        git_branch.as_deref().unwrap_or("unknown"),
        git_changed_files,
        unpushed_commits,
        dominant_model.as_deref().unwrap_or("auto"),
        next_steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {}", i + 1, s))
            .collect::<Vec<_>>()
            .join("\n")
    );

    Ok(ProjectAdvisorBriefDto {
        project_id: proj.id.clone(),
        project_slug: proj.slug.clone(),
        project_name: proj.name.clone(),
        status: proj.status,
        stale_days: proj.stale_days,
        stalled: proj.stalled,
        local_path: proj.local_path.clone(),
        github_repo: proj.github_repo.clone(),
        dominant_client,
        dominant_model,
        top_models,
        completion_pct,
        stage_label,
        git_branch,
        git_dirty,
        git_changed_files,
        unpushed_commits,
        stash_count,
        worktrees,
        open_prs_count,
        failed_ci_count,
        pending_milestones,
        latest_handoff_summary: proj.latest_handoff_summary.clone(),
        latest_next_action: proj.next_action.clone(),
        silent_progress_alert: silent_sessions > 0,
        linked_ideas_count,
        deterministic_next_steps: next_steps,
        pre_ship_checks,
        storyline,
        task_context_pack,
    })
}

pub fn build_project_advisor_brief(
    conn: &Connection,
    _data_root: &Path,
    _roots: &ResolvedClientRoots,
    stale_days: u32,
    id_or_slug: &str,
) -> WpResult<ProjectAdvisorBriefDto> {
    let proj = resolve_project(conn, stale_days, id_or_slug)?;
    let all_projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
    let mut proj_matcher = ProjectPathMatcher::new(&all_projects);
    let sessions = load_session_intel_rows(conn)?;
    build_project_brief_inner(conn, &proj, &sessions, &mut proj_matcher)
}

pub fn build_portfolio_brief(
    conn: &Connection,
    _data_root: &Path,
    _roots: &ResolvedClientRoots,
    stale_days: u32,
) -> WpResult<PortfolioBriefDto> {
    let projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
    let mut proj_matcher = ProjectPathMatcher::new(&projects);
    let sessions = load_session_intel_rows(conn)?;

    let mut summaries = Vec::with_capacity(projects.len());
    let mut stalled_decisions = Vec::new();
    let mut hygiene_alerts = Vec::new();
    let mut silent_progress_projects = Vec::new();

    for proj in &projects {
        if proj.status == ProjectStatus::Archived {
            continue;
        }
        let brief = build_project_brief_inner(conn, proj, &sessions, &mut proj_matcher)?;
        if brief.stalled {
            let action = if brief.completion_pct >= 70 || brief.open_prs_count > 0 {
                "finish_sprint"
            } else if brief.git_dirty {
                "revive"
            } else {
                "pause_archive"
            };
            stalled_decisions.push(StalledDecisionCardDto {
                project_id: brief.project_id.clone(),
                project_slug: brief.project_slug.clone(),
                project_name: brief.project_name.clone(),
                stale_days: brief.stale_days,
                completion_pct: brief.completion_pct,
                dirty_files: brief.git_changed_files,
                open_prs: brief.open_prs_count,
                recommended_action: action.to_string(),
                rationale: format!(
                    "Stale for {}d ({}% done, {} dirty files).",
                    brief.stale_days, brief.completion_pct, brief.git_changed_files
                ),
                quick_steps: brief
                    .deterministic_next_steps
                    .iter()
                    .take(2)
                    .cloned()
                    .collect(),
            });
        }
        let last_handoff_at = brief
            .storyline
            .iter()
            .find(|s| s.kind == "handoff" && !s.timestamp.is_empty())
            .map(|s| s.timestamp.clone());
        let last_session_at = brief
            .storyline
            .iter()
            .find(|s| s.kind == "session" && !s.timestamp.is_empty())
            .map(|s| s.timestamp.clone());
        let hygiene = ProjectHygieneItemDto {
            project_id: brief.project_id.clone(),
            project_slug: brief.project_slug.clone(),
            project_name: brief.project_name.clone(),
            branch: brief.git_branch.clone(),
            dirty: brief.git_dirty,
            changed_files: brief.git_changed_files,
            unpushed_commits: brief.unpushed_commits,
            stash_count: brief.stash_count,
            worktree_count: brief.worktrees.len(),
            silent_progress_sessions: u32::from(brief.silent_progress_alert),
            last_handoff_at,
            last_session_at,
        };
        if brief.git_dirty || brief.unpushed_commits > 0 || brief.worktrees.len() > 1 {
            hygiene_alerts.push(hygiene.clone());
        }
        if brief.silent_progress_alert {
            silent_progress_projects.push(hygiene);
        }
        summaries.push(brief);
    }

    let in_progress_count = summaries
        .iter()
        .filter(|s| s.status == ProjectStatus::InProgress)
        .count() as u32;
    let stalled_count = summaries.iter().filter(|s| s.stalled).count() as u32;
    let completed_count = projects
        .iter()
        .filter(|p| p.status == ProjectStatus::Completed)
        .count() as u32;
    let near_finish_count = summaries
        .iter()
        .filter(|s| s.status == ProjectStatus::InProgress && s.completion_pct >= 70)
        .count() as u32;

    let overload_level = if in_progress_count <= 3 {
        "healthy"
    } else if in_progress_count <= 5 {
        "elevated"
    } else {
        "overloaded"
    }
    .to_string();

    let focus_projects: Vec<String> = summaries
        .iter()
        .filter(|s| s.status == ProjectStatus::InProgress)
        .take(3)
        .map(|s| s.project_name.clone())
        .collect();

    let mut daily_focus_items = Vec::new();
    for s in summaries
        .iter()
        .filter(|s| s.status == ProjectStatus::InProgress)
        .take(3)
    {
        if let Some(step) = s.deterministic_next_steps.first() {
            daily_focus_items.push(format!("{}: {}", s.project_name, step));
        }
    }
    if daily_focus_items.is_empty() {
        daily_focus_items
            .push("Pick one active project and record its next milestone.".to_string());
    }

    Ok(PortfolioBriefDto {
        generated_at: Utc::now().to_rfc3339(),
        wip_health: WipHealthDto {
            total_projects: projects.len() as u32,
            in_progress_count,
            stalled_count,
            completed_count,
            near_finish_count,
            overload_level,
            recommended_wip_limit: 3,
            focus_projects,
        },
        daily_focus_items,
        stalled_decisions,
        hygiene_alerts,
        silent_progress_projects,
        project_summaries: summaries,
    })
}

pub fn build_advisor_context_bundle(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    req: BuildAdvisorContextRequest,
) -> WpResult<AdvisorContextBundleDto> {
    let scenario = if req.scenario.trim().is_empty() {
        "global".to_string()
    } else {
        req.scenario.trim().to_string()
    };
    let normalized_target_id = req
        .target_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let budget_mode = match req
        .budget_mode
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("deep") => "deep".to_string(),
        Some("standard") => "standard".to_string(),
        _ => "compact".to_string(),
    };
    let limits = DepthLimits::for_mode(&budget_mode);

    let normalized_project_ids: Vec<String> = {
        let mut set = BTreeSet::new();
        for raw in &req.project_ids {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                set.insert(trimmed.to_string());
            }
        }
        set.into_iter().collect()
    };
    let project_id_filter: HashSet<&str> =
        normalized_project_ids.iter().map(String::as_str).collect();
    let section_filter = SectionFilter::from_request(&req.include_sections);

    let all_projects = list_projects_raw(conn, stale_days, ListProjectsQuery::default())?;
    let mut scoped_projects: Vec<ProjectDto> = if !project_id_filter.is_empty() {
        all_projects
            .iter()
            .filter(|p| {
                project_id_filter.contains(p.id.as_str())
                    || project_id_filter.contains(p.slug.as_str())
            })
            .cloned()
            .collect()
    } else {
        all_projects
            .iter()
            .filter(|p| p.status != ProjectStatus::Archived)
            .cloned()
            .collect()
    };
    sort_projects_for_advisor(&mut scoped_projects);

    // Resolve single-project brief target if requested via target_id or a single project_id.
    let project_brief_target: Option<String> = if scenario == "project_brief" {
        if let Some(ref tid) = normalized_target_id {
            Some(tid.clone())
        } else if normalized_project_ids.len() == 1 {
            Some(normalized_project_ids[0].clone())
        } else {
            None
        }
    } else {
        None
    };

    let mut project_scope_paths = collect_existing_scope_paths(&scoped_projects);
    let mut included_projects_count = scoped_projects.len();

    let mut capsules = Vec::new();
    let mut sections = Vec::new();

    match (scenario.as_str(), project_brief_target.as_deref()) {
        ("project_brief", Some(tid)) => {
            let brief = build_project_advisor_brief(conn, data_root, roots, stale_days, tid)?;
            let target_proj_opt = all_projects
                .iter()
                .find(|p| p.id == brief.project_id)
                .cloned();
            let scoped_single: Vec<ProjectDto> = target_proj_opt.into_iter().collect();
            project_scope_paths = collect_existing_scope_paths(&scoped_single);
            included_projects_count = 1;

            let scoped_ids: HashSet<String> = [brief.project_id.clone()].into_iter().collect();
            let session_summary = query_project_session_digests(
                conn,
                &all_projects,
                &scoped_ids,
                limits.sessions_per_project,
            )?;
            let recent_commits = brief
                .local_path
                .as_deref()
                .map(Path::new)
                .map(|p| recent_git_commits(p, limits.commits_per_project))
                .unwrap_or_default();
            let dirty_sample = brief
                .local_path
                .as_deref()
                .map(Path::new)
                .map(|p| recent_dirty_files(p, limits.dirty_files_per_project))
                .unwrap_or_default();
            let recent_sessions = session_summary
                .recent_by_project
                .get(&brief.project_id)
                .cloned()
                .unwrap_or_default();
            let total_proj_sessions = session_summary
                .total_sessions_by_project
                .get(&brief.project_id)
                .copied()
                .unwrap_or(0);

            let passed_checks = brief.pre_ship_checks.iter().filter(|c| c.passed).count();
            let total_checks = brief.pre_ship_checks.len();
            let path_display = brief
                .local_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("`{s}`"))
                .unwrap_or_else(|| "(no local path)".to_string());

            if section_filter.has("projects") {
                sections.push(format!(
                    "### Project Brief: {} (`{}`)\nPath: {path_display}\nStatus: {} · Stage: {} ({}%) · Stale: {}d · Linked ideas: {}\n{}",
                    brief.project_name,
                    brief.project_slug,
                    brief.status.as_str(),
                    brief.stage_label,
                    brief.completion_pct,
                    brief.stale_days,
                    brief.linked_ideas_count,
                    brief.task_context_pack
                ));

                if !dirty_sample.is_empty() {
                    let mut dlines = vec![format!(
                        "### Dirty Files ({} changed)",
                        brief.git_changed_files
                    )];
                    for f in &dirty_sample {
                        dlines.push(format!("- `{f}`"));
                    }
                    sections.push(dlines.join("\n"));
                }

                if !recent_commits.is_empty() {
                    let mut clines = vec!["### Recent Git Commits".to_string()];
                    for c in &recent_commits {
                        clines.push(format!("- `{c}`"));
                    }
                    sections.push(clines.join("\n"));
                }

                if !brief.pre_ship_checks.is_empty() {
                    let mut lines = vec![format!(
                        "### Pre-Ship Readiness ({passed_checks}/{total_checks})"
                    )];
                    for chk in &brief.pre_ship_checks {
                        let mark = if chk.passed { "[x]" } else { "[ ]" };
                        lines.push(format!("- {mark} {}: {}", chk.label, chk.detail));
                    }
                    sections.push(lines.join("\n"));
                }

                if !brief.pending_milestones.is_empty() {
                    let mut lines = vec!["### Pending Milestones".to_string()];
                    for ms in brief
                        .pending_milestones
                        .iter()
                        .take(limits.milestones_per_project)
                    {
                        lines.push(format!("- {ms}"));
                    }
                    sections.push(lines.join("\n"));
                }

                if let Some(ref hs) = brief.latest_handoff_summary {
                    if !hs.trim().is_empty() {
                        sections.push(format!(
                            "### Latest Handoff\n{}",
                            truncate_chars(hs.trim(), limits.handoff_chars)
                        ));
                    }
                }
            }

            if section_filter.has("sessions") {
                if !recent_sessions.is_empty() {
                    let mut slines = vec![format!(
                        "### Recent AI Sessions ({total_proj_sessions} total)"
                    )];
                    for s in &recent_sessions {
                        let model = s.primary_model.as_deref().unwrap_or("auto");
                        slines.push(format!(
                            "- [{} · {} · {}] {} ({} msgs)",
                            short_date(s.updated_at.as_deref()),
                            s.client.as_str(),
                            model,
                            s.title,
                            s.message_count
                        ));
                    }
                    sections.push(slines.join("\n"));
                } else if !brief.storyline.is_empty() {
                    let mut lines = vec!["### Recent Activity".to_string()];
                    for ev in brief.storyline.iter().take(4) {
                        lines.push(format!(
                            "- [{}] {}",
                            ev.kind,
                            truncate_chars(&ev.title, 120)
                        ));
                    }
                    sections.push(lines.join("\n"));
                }
            }

            if section_filter.has("experiences") && budget_mode != "compact" {
                let mut exps = list_experience_cards(conn, false)?;
                exps.sort_by(|a, b| {
                    b.pinned
                        .cmp(&a.pinned)
                        .then_with(|| b.updated_at.cmp(&a.updated_at))
                });
                if !exps.is_empty() {
                    let mut elines = vec!["### Pinned & Recent Experiences".to_string()];
                    for ex in exps.iter().take(limits.experiences.min(6)) {
                        let pin = if ex.pinned { "[pinned] " } else { "" };
                        elines.push(format!(
                            "- {pin}{}: {}",
                            ex.title,
                            truncate_chars(&ex.summary, 160)
                        ));
                    }
                    sections.push(elines.join("\n"));
                }
            }

            capsules.push(EvidenceCapsuleDto {
                kind: "git".to_string(),
                label: format!(
                    "Git: {} ({} dirty · {} commits)",
                    brief.git_branch.as_deref().unwrap_or("none"),
                    brief.git_changed_files,
                    recent_commits.len()
                ),
                detail: format!(
                    "Unpushed: {}, Stash: {}, Worktrees: {}",
                    brief.unpushed_commits,
                    brief.stash_count,
                    brief.worktrees.len()
                ),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "readiness".to_string(),
                label: format!(
                    "Pre-Ship {passed_checks}/{total_checks} · {}%",
                    brief.completion_pct
                ),
                detail: format!(
                    "Stage: {} · Open PRs: {} · Failed CI: {}",
                    brief.stage_label, brief.open_prs_count, brief.failed_ci_count
                ),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "sessions".to_string(),
                label: format!(
                    "Sessions: {} · {}",
                    total_proj_sessions,
                    brief.dominant_model.as_deref().unwrap_or("auto")
                ),
                detail: recent_sessions
                    .first()
                    .map(|s| format!("Latest: {}", truncate_chars(&s.title, 72)))
                    .unwrap_or_else(|| {
                        format!(
                            "Client: {}",
                            brief.dominant_client.map(|c| c.as_str()).unwrap_or("auto")
                        )
                    }),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "milestones".to_string(),
                label: format!("Milestones: {} pending", brief.pending_milestones.len()),
                detail: brief
                    .pending_milestones
                    .first()
                    .map(|m| truncate_chars(m, 80))
                    .unwrap_or_else(|| "All tracked milestones complete".to_string()),
            });
        }
        ("skill_audit", _) => {
            let audit = compute_skill_audit_overview(conn, data_root, roots)?;
            sections.push(format!(
                "### Skill Audit\nTotal: {} | Core: {} | Unused: {} | Drift: {} | Desc tokens: ~{}",
                audit.total_skills,
                audit.core_skills,
                audit.unused_skills,
                audit.drift_count,
                audit.total_description_tokens
            ));
            if audit.skills.is_empty() {
                sections.push(
                    "### Inventory\nNo local skills discovered yet. Install or author reusable SKILL.md files to track trigger overlap and cross-client parity."
                        .to_string(),
                );
            } else {
                let mut rows = vec!["### Audited Skills".to_string()];
                for sk in audit.skills.iter().take(limits.top_skills.max(12)) {
                    let warn_str = if sk.lint.warnings.is_empty() {
                        "clean".to_string()
                    } else {
                        sk.lint.warnings.join("; ")
                    };
                    rows.push(format!(
                        "- `{}` [{}] score={} 30d={} trend={} ({})",
                        sk.slug,
                        sk.grade,
                        sk.composite_score,
                        sk.usage.mentions_30d,
                        sk.usage.trend,
                        warn_str
                    ));
                }
                sections.push(rows.join("\n"));
            }
            if !audit.overlap_pairs.is_empty() {
                let mut ov = vec!["### Trigger Overlap Candidates".to_string()];
                let ov_limit = if budget_mode == "deep" { 16 } else { 6 };
                for pair in audit.overlap_pairs.iter().take(ov_limit) {
                    ov.push(format!(
                        "- `{}` <-> `{}` ({:.0}%): {}",
                        pair.skill_a,
                        pair.skill_b,
                        pair.similarity * 100.0,
                        pair.shared_keywords.join(", ")
                    ));
                }
                sections.push(ov.join("\n"));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "skills".to_string(),
                label: format!(
                    "Skills: {} audited ({} drift)",
                    audit.total_skills, audit.drift_count
                ),
                detail: format!(
                    "Core: {}, Unused: {}, Overlap pairs: {}",
                    audit.core_skills,
                    audit.unused_skills,
                    audit.overlap_pairs.len()
                ),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "tokens".to_string(),
                label: format!("Boot Tax: ~{} desc tokens", audit.total_description_tokens),
                detail: if audit.overlap_pairs.is_empty() {
                    "No high-similarity trigger overlap detected".to_string()
                } else {
                    format!(
                        "{} potential trigger overlap pair(s)",
                        audit.overlap_pairs.len()
                    )
                },
            });
        }
        ("instructions_audit", _) => {
            let ins = audit_instructions(conn, data_root, roots)?;
            let present_cnt = ins.clients.iter().filter(|c| c.exists).count();
            sections.push(format!(
                "### Instructions Audit (Read-Only)\nOverall score: {}/100 | Present clients: {}/{}",
                ins.overall_score,
                present_cnt,
                ins.clients.len()
            ));
            let mut client_lines = vec!["### Client Instruction Files".to_string()];
            for c in &ins.clients {
                let status = if c.exists { "present" } else { "missing" };
                client_lines.push(format!(
                    "- {} (`{}`): {} · {} bytes (~{} tokens), {} rules, score={}/100",
                    c.label,
                    c.client.as_str(),
                    status,
                    c.byte_count,
                    c.estimated_tokens,
                    c.rule_item_count,
                    c.score
                ));
            }
            sections.push(client_lines.join("\n"));
            if !ins.findings.is_empty() {
                let mut flines = vec!["### Findings".to_string()];
                let flim = if budget_mode == "deep" { 20 } else { 10 };
                for f in ins.findings.iter().take(flim) {
                    flines.push(format!("- [{}] {}: {}", f.severity, f.title, f.detail));
                }
                sections.push(flines.join("\n"));
            }
            if !ins.drift_rows.is_empty() && budget_mode != "compact" {
                let mut dlines = vec!["### Rule Drift Matrix".to_string()];
                let dlim = if budget_mode == "deep" { 16 } else { 8 };
                for row in ins.drift_rows.iter().take(dlim) {
                    let missing: Vec<&str> = row.missing_in.iter().map(|c| c.as_str()).collect();
                    dlines.push(format!(
                        "- \"{}\" (missing in: {})",
                        truncate_chars(&row.rule_excerpt, 100),
                        missing.join(", ")
                    ));
                }
                sections.push(dlines.join("\n"));
            }
            if !ins.mcp_parity.is_empty() {
                let mut mlines = vec!["### MCP Server Parity".to_string()];
                let mlim = if budget_mode == "deep" { 16 } else { 8 };
                for m in ins.mcp_parity.iter().take(mlim) {
                    let present: Vec<&str> = m.present_in.iter().map(|c| c.as_str()).collect();
                    let missing: Vec<&str> = m.missing_in.iter().map(|c| c.as_str()).collect();
                    mlines.push(format!(
                        "- `{}`: present=[{}] missing=[{}]",
                        m.server_name,
                        present.join(", "),
                        missing.join(", ")
                    ));
                }
                sections.push(mlines.join("\n"));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "instructions".to_string(),
                label: format!("Instruction Score: {}/100", ins.overall_score),
                detail: format!(
                    "{}/{} clients present · {} finding(s)",
                    present_cnt,
                    ins.clients.len(),
                    ins.findings.len()
                ),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "parity".to_string(),
                label: format!(
                    "Drift: {} rule(s) · {} MCP server(s)",
                    ins.drift_rows.len(),
                    ins.mcp_parity.len()
                ),
                detail: if ins.drift_rows.is_empty() {
                    "Active client rule bullets are aligned".to_string()
                } else {
                    format!(
                        "Top drift: {}",
                        truncate_chars(&ins.drift_rows[0].rule_excerpt, 80)
                    )
                },
            });
        }
        ("habits", _) => {
            let habits = compute_workflow_habits_readonly(conn, data_root, roots, stale_days, 30)?;
            let scoped_id_set: HashSet<&str> =
                scoped_projects.iter().map(|p| p.id.as_str()).collect();
            let peak_str = if habits.peak_hours.is_empty() {
                "n/a".to_string()
            } else {
                habits
                    .peak_hours
                    .iter()
                    .map(|h| format!("{h:02}:00"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            sections.push(format!(
                "### Workflow Habits (30d)\nHealth: {}/100 | Sessions: {} | Dominant: {} + {}\nPeak hours: {} | Late night: {:.1}% | Avg projects/day: {:.1}",
                habits.health_score.overall,
                habits.total_sessions_analyzed,
                habits.dominant_client.map(|c| c.as_str()).unwrap_or("none"),
                habits.dominant_model.as_deref().unwrap_or("none"),
                peak_str,
                habits.late_night_share_pct,
                habits.context_switch_avg_projects_per_day
            ));
            let mut pillar_lines = vec!["### Health Pillars".to_string()];
            for p in &habits.health_score.pillars {
                pillar_lines.push(format!("- **{}**: {}/100 ({})", p.label, p.score, p.detail));
            }
            sections.push(pillar_lines.join("\n"));

            let filtered_matrix: Vec<_> = habits
                .project_model_matrix
                .iter()
                .filter(|row| {
                    project_id_filter.is_empty() || scoped_id_set.contains(row.project_id.as_str())
                })
                .collect();
            if !filtered_matrix.is_empty() {
                let mut mlines = vec!["### Project x Model Matrix".to_string()];
                for row in filtered_matrix.iter().take(limits.matrix_rows) {
                    mlines.push(format!(
                        "- {} -> {} ({} sessions, ~{} tokens)",
                        row.project_name,
                        row.dominant_model.as_deref().unwrap_or("n/a"),
                        row.total_sessions,
                        row.token_estimate
                    ));
                }
                sections.push(mlines.join("\n"));
            }
            if !habits.boot_taxes.is_empty() {
                let mut blines = vec!["### Client Boot Tax".to_string()];
                for bt in &habits.boot_taxes {
                    blines.push(format!(
                        "- `{}`: {} total tokens (instructions {}, skills {} across {} skill(s))",
                        bt.client.as_str(),
                        bt.total_boot_tokens,
                        bt.instruction_tokens,
                        bt.skill_description_tokens,
                        bt.skill_count
                    ));
                }
                sections.push(blines.join("\n"));
            }
            if !habits.burn_spikes.is_empty() && budget_mode != "compact" {
                let mut slines = vec!["### High-Burn / Loop Suspect Sessions".to_string()];
                for sp in habits.burn_spikes.iter().take(8) {
                    slines.push(format!(
                        "- [{}] `{}` {}: {} ({} msgs, ~{} tok)",
                        sp.flag,
                        sp.client.as_str(),
                        sp.project_name.as_deref().unwrap_or("unlinked"),
                        truncate_chars(&sp.title, 80),
                        sp.message_count,
                        sp.token_estimate
                    ));
                }
                sections.push(slines.join("\n"));
            }
            if !habits.experiences.is_empty() && section_filter.has("experiences") {
                let mut elines = vec!["### Active Experience Cards".to_string()];
                for ex in habits.experiences.iter().take(limits.experiences) {
                    elines.push(format!(
                        "- [{}] {}: {}",
                        ex.category,
                        ex.title,
                        truncate_chars(&ex.summary, 140)
                    ));
                }
                sections.push(elines.join("\n"));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "habits".to_string(),
                label: format!(
                    "Health {}/100 · {} sessions",
                    habits.health_score.overall, habits.total_sessions_analyzed
                ),
                detail: format!(
                    "Late night: {:.1}% · Peak: {}",
                    habits.late_night_share_pct, peak_str
                ),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "boot_tax".to_string(),
                label: format!(
                    "{} clients · {} experiences",
                    habits.boot_taxes.len(),
                    habits.experiences.len()
                ),
                detail: format!(
                    "Burn spikes: {} · Models tracked: {}",
                    habits.burn_spikes.len(),
                    habits.model_roi.len()
                ),
            });
        }
        ("weekly_retro", _) => {
            let retro = generate_weekly_retro(conn, data_root, roots, stale_days, 7)?;
            sections.push(retro.markdown_export.clone());

            let want_projects = section_filter.has("projects");
            let want_sessions = section_filter.has("sessions");
            let scoped_id_set: HashSet<String> =
                scoped_projects.iter().map(|p| p.id.clone()).collect();
            let detail_limit = if !project_id_filter.is_empty() {
                scoped_projects.len().min(50)
            } else {
                limits.max_projects_detail
            };
            let projects_for_detail: Vec<ProjectDto> =
                scoped_projects.iter().take(detail_limit).cloned().collect();

            let git_map = if want_projects {
                collect_fast_git_snapshots(
                    &projects_for_detail,
                    limits.commits_per_project,
                    limits.dirty_files_per_project,
                )
            } else {
                HashMap::new()
            };
            let session_summary = if want_projects || want_sessions {
                query_project_session_digests(
                    conn,
                    &all_projects,
                    &scoped_id_set,
                    limits.sessions_per_project,
                )?
            } else {
                WorkspaceSessionSummary::default()
            };
            let insights = if want_projects {
                gather_scoped_project_insights(
                    conn,
                    &projects_for_detail,
                    &git_map,
                    &session_summary,
                )?
            } else {
                Vec::new()
            };

            if want_projects && !project_scope_paths.is_empty() {
                let mut rlines = vec!["### Scoped Repository Roots (Read-Only)".to_string()];
                for p in &project_scope_paths {
                    rlines.push(format!("- `{p}`"));
                }
                sections.push(rlines.join("\n"));
            }

            if want_projects && !insights.is_empty() {
                let mut blocks = vec![format!(
                    "### Scoped Projects & Weekly Git Activity ({}/{})",
                    insights.len(),
                    scoped_projects.len()
                )];
                for ins in &insights {
                    blocks.push(render_project_insight_block(ins, limits, want_sessions));
                }
                sections.push(blocks.join("\n\n"));
            } else if want_sessions && !session_summary.recent_by_project.is_empty() {
                let mut slines = vec!["### Recent AI Sessions (Scoped)".to_string()];
                for p in &projects_for_detail {
                    if let Some(digests) = session_summary.recent_by_project.get(&p.id) {
                        if !digests.is_empty() {
                            slines.push(format!("- **{}**:", p.name));
                            for d in digests.iter().take(limits.sessions_per_project) {
                                let model = d.primary_model.as_deref().unwrap_or("auto");
                                slines.push(format!(
                                    "  - [{} · {} · {}] {}",
                                    short_date(d.updated_at.as_deref()),
                                    d.client.as_str(),
                                    model,
                                    d.title
                                ));
                            }
                        }
                    }
                }
                sections.push(slines.join("\n"));
            }

            if section_filter.has("experiences") && budget_mode != "compact" {
                let mut exps = list_experience_cards(conn, false)?;
                exps.sort_by(|a, b| {
                    b.pinned
                        .cmp(&a.pinned)
                        .then_with(|| b.updated_at.cmp(&a.updated_at))
                });
                if !exps.is_empty() {
                    let mut elines = vec!["### Pinned & Recent Experiences".to_string()];
                    for ex in exps.iter().take(limits.experiences) {
                        let pin = if ex.pinned { "[pinned] " } else { "" };
                        elines.push(format!(
                            "- {pin}{}: {}",
                            ex.title,
                            truncate_chars(&ex.summary, 160)
                        ));
                    }
                    sections.push(elines.join("\n"));
                }
            }

            let dirty_repos = insights.iter().filter(|i| i.git.dirty).count();
            let total_commits: usize = insights.iter().map(|i| i.git.recent_commits.len()).sum();

            capsules.push(EvidenceCapsuleDto {
                kind: "retro".to_string(),
                label: format!(
                    "Retro {}d · {} sessions · {} handoffs",
                    retro.window_days, retro.total_sessions, retro.total_handoffs
                ),
                detail: format!(
                    "Milestones: {}, PRs: {}, Releases: {}",
                    retro.completed_milestones, retro.merged_prs, retro.releases_count
                ),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "git".to_string(),
                label: format!(
                    "Scoped: {} repo(s) · {} dirty · {} commits",
                    scoped_projects.len(),
                    dirty_repos,
                    total_commits
                ),
                detail: if insights.is_empty() {
                    "No tracked local repositories in scope".to_string()
                } else {
                    insights
                        .iter()
                        .take(3)
                        .map(|i| {
                            format!(
                                "{} ({})",
                                i.project.name,
                                i.git.branch.as_deref().unwrap_or("n/a")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" · ")
                },
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "focus".to_string(),
                label: format!(
                    "Active: {} · Stalled: {}",
                    retro.active_projects.len(),
                    retro.stalled_projects.len()
                ),
                detail: retro
                    .next_week_focus
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Define top 1-3 goals for the next sprint.".to_string()),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "sessions".to_string(),
                label: format!(
                    "Stack: {} + {}",
                    retro.top_client.map(|c| c.as_str()).unwrap_or("auto"),
                    retro.top_model.as_deref().unwrap_or("auto")
                ),
                detail: format!(
                    "Indexed sessions: {} · Unimported workspaces: {}",
                    session_summary.total_sessions_indexed,
                    session_summary.unimported_workspaces_count
                ),
            });
        }
        ("friction_distill", _) => {
            let report = distill_friction_patterns(conn, 50)?;
            let experiences = list_experience_cards(conn, false)?;
            sections.push(format!(
                "### Friction Distillation\nScanned sessions: {} | Patterns detected: {}",
                report.scanned_sessions,
                report.patterns.len()
            ));
            if report.patterns.is_empty() {
                sections.push(
                    "### Patterns\nNo recurring correction/retry friction patterns detected in recent sessions. Keep recording concise handoffs and pin successful workflow rules."
                        .to_string(),
                );
            } else {
                let mut plines = vec!["### Recurring Friction Patterns".to_string()];
                let plim = if budget_mode == "deep" { 12 } else { 6 };
                for pat in report.patterns.iter().take(plim) {
                    plines.push(format!(
                        "- **{}** ({} hits): {}\n  Draft rule: {}",
                        pat.category, pat.occurrences, pat.pattern_summary, pat.draft_rule
                    ));
                }
                sections.push(plines.join("\n"));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "friction".to_string(),
                label: format!(
                    "Scanned {} sessions · {} pattern(s)",
                    report.scanned_sessions,
                    report.patterns.len()
                ),
                detail: report
                    .patterns
                    .first()
                    .map(|p| format!("Top: {} ({} hits)", p.category, p.occurrences))
                    .unwrap_or_else(|| "Zero friction clusters detected".to_string()),
            });
            capsules.push(EvidenceCapsuleDto {
                kind: "experiences".to_string(),
                label: format!("{} experience card(s)", experiences.len()),
                detail: format!("{} pinned", experiences.iter().filter(|e| e.pinned).count()),
            });
        }
        ("task_routing", _) => {
            let extra_desc = req
                .extra_query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(desc) = extra_desc {
                let rec = recommend_task_route(
                    conn,
                    data_root,
                    roots,
                    stale_days,
                    TaskRouteRequest {
                        task_description: desc.to_string(),
                        project_id: normalized_target_id.clone(),
                        available_models: Vec::new(),
                    },
                )?;
                sections.push(format!(
                    "### Task Routing Recommendation\nCategory: `{}` | Client: `{}` | Model: `{}`\nSkills: {}\nRationale:\n{}\n\nOpening Prompt:\n{}",
                    rec.task_category,
                    rec.recommended_client.as_str(),
                    rec.recommended_model,
                    if rec.recommended_skills.is_empty() {
                        "none".to_string()
                    } else {
                        rec.recommended_skills.join(", ")
                    },
                    rec.rationale
                        .iter()
                        .map(|r| format!("- {r}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    rec.opening_prompt
                ));
                capsules.push(EvidenceCapsuleDto {
                    kind: "routing".to_string(),
                    label: format!(
                        "{} -> {} + {}",
                        rec.task_category,
                        rec.recommended_client.as_str(),
                        rec.recommended_model
                    ),
                    detail: rec.rationale.join(" | "),
                });
            } else {
                let habits =
                    compute_workflow_habits_readonly(conn, data_root, roots, stale_days, 30)?;
                let modes = list_work_modes(conn)?;
                sections.push(format!(
                    "### Task Routing Baseline\nDominant stack: {} + {} | Saved work modes: {}",
                    habits
                        .dominant_client
                        .map(|c| c.as_str())
                        .unwrap_or("codex"),
                    habits.dominant_model.as_deref().unwrap_or("auto"),
                    modes.len()
                ));
                capsules.push(EvidenceCapsuleDto {
                    kind: "routing".to_string(),
                    label: format!(
                        "Default: {} + {}",
                        habits
                            .dominant_client
                            .map(|c| c.as_str())
                            .unwrap_or("codex"),
                        habits.dominant_model.as_deref().unwrap_or("auto")
                    ),
                    detail: format!("{} work mode(s) configured", modes.len()),
                });
            }
        }
        ("error_triage", _) => {
            let err_input = req
                .extra_query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(raw_err) = err_input {
                let tri = triage_error(
                    conn,
                    data_root,
                    stale_days,
                    ErrorTriageRequest {
                        error_text: raw_err.to_string(),
                        project_id: normalized_target_id.clone(),
                    },
                )?;
                let err_chars = if budget_mode == "deep" { 3200 } else { 1200 };
                sections.push(format!(
                    "### Error Triage (Sanitized)\nKeywords: {}\nLocal matches: {}\n```\n{}\n```",
                    if tri.query_terms.is_empty() {
                        "none".to_string()
                    } else {
                        tri.query_terms.join(", ")
                    },
                    tri.local_matches.len(),
                    truncate_chars(&tri.sanitized_error_text, err_chars)
                ));
                if !tri.local_matches.is_empty() {
                    let mut ml = vec!["### Matched Local History".to_string()];
                    let mlim = if budget_mode == "deep" { 10 } else { 5 };
                    for m in tri.local_matches.iter().take(mlim) {
                        ml.push(format!(
                            "- [{}] {}: {}",
                            m.source_type,
                            m.title,
                            truncate_chars(&m.excerpt, 140)
                        ));
                    }
                    sections.push(ml.join("\n"));
                }
                capsules.push(EvidenceCapsuleDto {
                    kind: "triage".to_string(),
                    label: format!("{} local match(es)", tri.local_matches.len()),
                    detail: format!("Terms: {}", tri.query_terms.join(", ")),
                });
            } else {
                sections.push(
                    "### Error Triage\nPaste a sanitized stack trace or compiler error in your prompt to search local memory, decisions, and session snippets."
                        .to_string(),
                );
                capsules.push(EvidenceCapsuleDto {
                    kind: "triage".to_string(),
                    label: "Error Triage Ready".to_string(),
                    detail: "Auto-redacts local paths and API tokens before search".to_string(),
                });
            }
        }
        _ => {
            let want_projects = section_filter.has("projects");
            let want_sessions = section_filter.has("sessions");
            let want_habits = section_filter.has("habits");
            let want_skills = section_filter.has("skills");
            let want_instructions = section_filter.has("instructions");
            let want_experiences = section_filter.has("experiences");

            let scoped_id_set: HashSet<String> =
                scoped_projects.iter().map(|p| p.id.clone()).collect();
            let detail_limit = if !project_id_filter.is_empty() {
                scoped_projects.len().min(50)
            } else {
                limits.max_projects_detail
            };
            let projects_for_detail: Vec<ProjectDto> =
                scoped_projects.iter().take(detail_limit).cloned().collect();

            // Load heavy session intel rows AT MOST ONCE (only if habits or skills are needed).
            let cached_session_rows: Option<Vec<SessionIntelRow>> = if want_habits || want_skills {
                Some(load_session_intel_rows(conn)?)
            } else {
                None
            };

            // Run parallel read-only filesystem/git work (git repo snapshots + single-pass skill scan)
            // concurrently so multi-project global context builds stay fast (< 2-3s even with 11+ repos).
            let (git_map, preloaded_skill_scan) = std::thread::scope(|s| {
                let skill_handle = want_skills
                    .then(|| s.spawn(|| scan_workbench_skills_for_audit(data_root, roots)));
                let git_map = if want_projects {
                    collect_fast_git_snapshots(
                        &projects_for_detail,
                        limits.commits_per_project,
                        limits.dirty_files_per_project,
                    )
                } else {
                    HashMap::new()
                };
                let skill_scan = skill_handle.and_then(|h| h.join().ok());
                (git_map, skill_scan)
            });

            let session_summary = if want_projects || want_sessions {
                query_project_session_digests(
                    conn,
                    &all_projects,
                    &scoped_id_set,
                    limits.sessions_per_project,
                )?
            } else {
                WorkspaceSessionSummary::default()
            };

            let insights = if want_projects {
                gather_scoped_project_insights(
                    conn,
                    &projects_for_detail,
                    &git_map,
                    &session_summary,
                )?
            } else {
                Vec::new()
            };

            let preloaded_skill_list = preloaded_skill_scan
                .as_ref()
                .map(|scan| scan.to_list_response());

            let habits = if want_habits {
                Some(compute_workflow_habits_readonly_with_cache(
                    conn,
                    data_root,
                    roots,
                    stale_days,
                    30,
                    &all_projects,
                    cached_session_rows.as_deref().unwrap_or(&[]),
                    preloaded_skill_list.as_ref(),
                )?)
            } else {
                None
            };

            let skill_audit = if want_skills {
                Some(compute_skill_audit_overview_with_cache(
                    conn,
                    data_root,
                    roots,
                    &all_projects,
                    cached_session_rows.as_deref().unwrap_or(&[]),
                    preloaded_skill_scan.as_ref(),
                )?)
            } else {
                None
            };

            let ins_audit = if want_instructions {
                Some(audit_instructions(conn, data_root, roots)?)
            } else {
                None
            };

            let mut experiences = if want_experiences {
                list_experience_cards(conn, false)?
            } else {
                Vec::new()
            };
            experiences.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            });

            let inbox_ideas = if want_projects {
                list_ideas(
                    conn,
                    crate::dto::ideas::ListIdeasQuery {
                        status: Some(crate::dto::common::IdeaStatus::Inbox),
                        limit: Some(50),
                        ..Default::default()
                    },
                )?
            } else {
                Vec::new()
            };

            let in_progress_count = scoped_projects
                .iter()
                .filter(|p| p.status == ProjectStatus::InProgress)
                .count() as u32;
            let stalled_count = scoped_projects.iter().filter(|p| p.stalled).count() as u32;
            let completed_count = scoped_projects
                .iter()
                .filter(|p| p.status == ProjectStatus::Completed)
                .count() as u32;
            let wip_limit = 3u32;
            let overload_level = if in_progress_count <= wip_limit {
                "healthy"
            } else if in_progress_count <= 5 {
                "elevated"
            } else {
                "overloaded"
            };
            let dirty_projects_count = insights.iter().filter(|i| i.git.dirty).count();
            let total_unpushed: u32 = insights.iter().map(|i| i.git.unpushed_commits).sum();
            let total_recent_commits: usize =
                insights.iter().map(|i| i.git.recent_commits.len()).sum();
            let hygiene_items: Vec<&ScopedProjectInsight> = insights
                .iter()
                .filter(|i| i.git.dirty || i.git.unpushed_commits > 0 || i.project.stalled)
                .collect();
            let scoped_sessions_total: u32 = scoped_projects
                .iter()
                .map(|p| {
                    session_summary
                        .total_sessions_by_project
                        .get(&p.id)
                        .copied()
                        .unwrap_or(0)
                })
                .sum();

            let mut daily_focus_items: Vec<String> = insights
                .iter()
                .filter(|i| i.project.status == ProjectStatus::InProgress)
                .take(4)
                .map(|i| format!("{}: {}", i.project.name, i.next_step))
                .collect();
            if daily_focus_items.is_empty() {
                if let Some(first) = insights.first() {
                    daily_focus_items.push(format!("{}: {}", first.project.name, first.next_step));
                } else {
                    daily_focus_items
                        .push("Pick one active project and record its next milestone.".to_string());
                }
            }

            // 1. Executive Portfolio Overview & Scope Roots (if projects enabled)
            if want_projects {
                let health_str = habits
                    .as_ref()
                    .map(|h| format!("{}/100", h.health_score.overall))
                    .unwrap_or_else(|| "n/a".to_string());
                let scope_note = if !project_id_filter.is_empty() {
                    format!(
                        "{} selected of {} tracked",
                        scoped_projects.len(),
                        all_projects.len()
                    )
                } else {
                    format!(
                        "{} active/tracked ({} total)",
                        scoped_projects.len(),
                        all_projects.len()
                    )
                };
                let mut portfolio_md = format!(
                    "### Global Portfolio\nHealth: {health_str} | Scope: {scope_note} ({in_progress_count} in-progress / WIP cap {wip_limit}, {completed_count} completed, {stalled_count} stalled)\nOverload: {overload_level} | Dirty repos: {dirty_projects_count} | Unpushed commits: {total_unpushed} | Inbox ideas: {}",
                    inbox_ideas.len()
                );
                if session_summary.unimported_workspaces_count > 0 {
                    let samples = if session_summary.unimported_workspace_samples.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " (e.g. {})",
                            session_summary.unimported_workspace_samples.join(", ")
                        )
                    };
                    portfolio_md.push_str(&format!(
                        "\nUnimported local workspaces seen in AI sessions: {}{samples}",
                        session_summary.unimported_workspaces_count
                    ));
                }
                sections.push(portfolio_md);

                if !project_scope_paths.is_empty() {
                    let mut root_lines =
                        vec!["### Scoped Repository Roots (Read-Only)".to_string()];
                    for rp in &project_scope_paths {
                        root_lines.push(format!("- `{rp}`"));
                    }
                    sections.push(root_lines.join("\n"));
                }

                let mut focus_lines = vec!["### Daily Focus".to_string()];
                for item in &daily_focus_items {
                    focus_lines.push(format!("- {item}"));
                }
                sections.push(focus_lines.join("\n"));
            }

            // 2. Workflow Habits & Health Pillars (early so compact mode always retains Health Pillars)
            if let Some(ref h) = habits {
                let peak_str = if h.peak_hours.is_empty() {
                    "n/a".to_string()
                } else {
                    h.peak_hours
                        .iter()
                        .map(|hr| format!("{hr:02}:00"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                sections.push(format!(
                    "### Workflow Habits (30d)\nHealth: {}/100 | Sessions (30d): {} | Dominant: {} + {}\nPeak hours: {} | Late night: {:.1}% | Avg projects/day: {:.1}",
                    h.health_score.overall,
                    h.total_sessions_analyzed,
                    h.dominant_client.map(|c| c.as_str()).unwrap_or("none"),
                    h.dominant_model.as_deref().unwrap_or("none"),
                    peak_str,
                    h.late_night_share_pct,
                    h.context_switch_avg_projects_per_day
                ));
                let mut pillar_lines = vec!["### Health Pillars".to_string()];
                for p in &h.health_score.pillars {
                    pillar_lines.push(format!("- **{}**: {}/100 ({})", p.label, p.score, p.detail));
                }
                sections.push(pillar_lines.join("\n"));
            }

            // 3. Deep Per-Project Blocks (real paths, git branch/dirty/commits, milestones, handoffs, recent AI sessions)
            if want_projects && !insights.is_empty() {
                let mut proj_blocks = vec![format!(
                    "### Scoped Projects & Git Activity ({}/{})",
                    insights.len(),
                    scoped_projects.len()
                )];
                for ins in &insights {
                    proj_blocks.push(render_project_insight_block(ins, limits, want_sessions));
                }
                sections.push(proj_blocks.join("\n\n"));
            }

            // 4. Standalone Sessions section (when sessions enabled without projects, or summary when enabled with projects)
            if want_sessions {
                if !want_projects {
                    let mut slines = vec![format!(
                        "### Recent AI Sessions (Scoped: {scoped_sessions_total} | Total indexed: {})",
                        session_summary.total_sessions_indexed
                    )];
                    let mut any = false;
                    for p in &projects_for_detail {
                        if let Some(digests) = session_summary.recent_by_project.get(&p.id) {
                            if !digests.is_empty() {
                                any = true;
                                let total_p = session_summary
                                    .total_sessions_by_project
                                    .get(&p.id)
                                    .copied()
                                    .unwrap_or(digests.len() as u32);
                                slines.push(format!("- **{}** ({total_p} sessions):", p.name));
                                for d in digests.iter().take(limits.sessions_per_project) {
                                    let model = d.primary_model.as_deref().unwrap_or("auto");
                                    slines.push(format!(
                                        "  - [{} · {} · {}] {} ({} msgs)",
                                        short_date(d.updated_at.as_deref()),
                                        d.client.as_str(),
                                        model,
                                        d.title,
                                        d.message_count
                                    ));
                                }
                            }
                        }
                    }
                    if !any {
                        slines.push(
                            "- No indexed AI sessions matched the scoped projects yet.".to_string(),
                        );
                    }
                    sections.push(slines.join("\n"));
                } else {
                    sections.push(format!(
                        "### Session Activity Summary\nTotal indexed sessions: {} | Scoped project sessions: {} | Unimported active workspaces: {}",
                        session_summary.total_sessions_indexed,
                        scoped_sessions_total,
                        session_summary.unimported_workspaces_count
                    ));
                }
            }

            // 5. Git Hygiene & Stalled Alerts
            if want_projects && !hygiene_items.is_empty() {
                let mut hlines = vec!["### Git Hygiene & Stalled Alerts".to_string()];
                for item in hygiene_items.iter().take(limits.hygiene_rows) {
                    let mut flags = Vec::new();
                    if item.git.dirty {
                        flags.push(format!("{} dirty", item.git.changed_files));
                    }
                    if item.git.unpushed_commits > 0 {
                        flags.push(format!("{} unpushed", item.git.unpushed_commits));
                    }
                    if item.project.stalled {
                        flags.push(format!("stalled {}d", item.project.stale_days));
                    }
                    hlines.push(format!(
                        "- **{}**: {} (next: {})",
                        item.project.name,
                        flags.join(", "),
                        item.next_step
                    ));
                }
                sections.push(hlines.join("\n"));
            }

            // 6. Scoped Project x Model Matrix & Boot Tax (when habits enabled)
            if let Some(ref h) = habits {
                let filtered_matrix: Vec<_> = h
                    .project_model_matrix
                    .iter()
                    .filter(|row| {
                        project_id_filter.is_empty()
                            || scoped_id_set.contains(row.project_id.as_str())
                    })
                    .collect();
                if !filtered_matrix.is_empty() {
                    let mut mlines = vec!["### Scoped Project x Model Matrix".to_string()];
                    for row in filtered_matrix.iter().take(limits.matrix_rows) {
                        mlines.push(format!(
                            "- {} -> {} ({} sessions, ~{} tokens)",
                            row.project_name,
                            row.dominant_model.as_deref().unwrap_or("n/a"),
                            row.total_sessions,
                            row.token_estimate
                        ));
                    }
                    sections.push(mlines.join("\n"));
                }
                if !h.boot_taxes.is_empty() && budget_mode != "compact" {
                    let mut blines = vec!["### Client Boot Tax".to_string()];
                    for bt in &h.boot_taxes {
                        blines.push(format!(
                            "- `{}`: ~{} boot tokens (rules {}, skills {} across {})",
                            bt.client.as_str(),
                            bt.total_boot_tokens,
                            bt.instruction_tokens,
                            bt.skill_description_tokens,
                            bt.skill_count
                        ));
                    }
                    sections.push(blines.join("\n"));
                }
                if !h.burn_spikes.is_empty() && budget_mode == "deep" {
                    let mut slines = vec!["### High-Burn Sessions".to_string()];
                    for sp in h.burn_spikes.iter().take(6) {
                        slines.push(format!(
                            "- [{}] `{}` {}: {} ({} msgs)",
                            sp.flag,
                            sp.client.as_str(),
                            sp.project_name.as_deref().unwrap_or("unlinked"),
                            truncate_chars(&sp.title, 72),
                            sp.message_count
                        ));
                    }
                    sections.push(slines.join("\n"));
                }
            }

            // 7. Top Skills & Drift Summary
            if let Some(ref sk_audit) = skill_audit {
                let mut sk_lines = vec![format!(
                    "### Skills & Drift Summary\nTotal: {} | Core: {} | Unused: {} | Drift: {} | Desc boot tokens: ~{}",
                    sk_audit.total_skills,
                    sk_audit.core_skills,
                    sk_audit.unused_skills,
                    sk_audit.drift_count,
                    sk_audit.total_description_tokens
                )];
                let mut ranked = sk_audit.skills.clone();
                ranked.sort_by(|a, b| {
                    b.usage
                        .mentions_30d
                        .cmp(&a.usage.mentions_30d)
                        .then_with(|| b.lint.cross_client_drift.cmp(&a.lint.cross_client_drift))
                        .then_with(|| b.composite_score.cmp(&a.composite_score))
                });
                for sk in ranked.iter().take(limits.top_skills) {
                    let drift_tag = if sk.lint.cross_client_drift {
                        " · drift"
                    } else {
                        ""
                    };
                    sk_lines.push(format!(
                        "- `{}` [{}] 30d={} score={}{drift_tag}",
                        sk.slug, sk.grade, sk.usage.mentions_30d, sk.composite_score
                    ));
                }
                if !sk_audit.overlap_pairs.is_empty() && budget_mode != "compact" {
                    for pair in sk_audit.overlap_pairs.iter().take(4) {
                        sk_lines.push(format!(
                            "- Overlap: `{}` <-> `{}` ({:.0}%)",
                            pair.skill_a,
                            pair.skill_b,
                            pair.similarity * 100.0
                        ));
                    }
                }
                sections.push(sk_lines.join("\n"));
            }

            // 8. 4-Client Instruction & Rules Parity
            if let Some(ref ins) = ins_audit {
                let present_cnt = ins.clients.iter().filter(|c| c.exists).count();
                let mut ilines = vec![format!(
                    "### 4-Client Rules & Instruction Parity\nOverall score: {}/100 | Present clients: {}/{} | Drift rows: {} | Findings: {}",
                    ins.overall_score,
                    present_cnt,
                    ins.clients.len(),
                    ins.drift_rows.len(),
                    ins.findings.len()
                )];
                for c in &ins.clients {
                    let st = if c.exists { "present" } else { "missing" };
                    ilines.push(format!(
                        "- {} (`{}`): {} · ~{} tok · {} rules · score {}/100",
                        c.label,
                        c.client.as_str(),
                        st,
                        c.estimated_tokens,
                        c.rule_item_count,
                        c.score
                    ));
                }
                if budget_mode != "compact" {
                    for f in ins.findings.iter().take(5) {
                        ilines.push(format!("- [{}] {}: {}", f.severity, f.title, f.detail));
                    }
                }
                sections.push(ilines.join("\n"));
            }

            // 9. Pinned & Recent Experiences
            if want_experiences {
                if experiences.is_empty() {
                    sections.push(
                        "### Pinned & Recent Experiences\nNo saved experience cards yet."
                            .to_string(),
                    );
                } else {
                    let mut elines = vec!["### Pinned & Recent Experiences".to_string()];
                    for ex in experiences.iter().take(limits.experiences) {
                        let pin = if ex.pinned { "[pinned] " } else { "" };
                        let mut line = format!(
                            "- {pin}[{}] {}: {}",
                            ex.category,
                            ex.title,
                            truncate_chars(&ex.summary, limits.handoff_chars)
                        );
                        if budget_mode != "compact" {
                            if let Some(ref rule) = ex.suggested_rule_text {
                                if !rule.trim().is_empty() {
                                    line.push_str(&format!(
                                        " | Rule: {}",
                                        truncate_chars(rule.trim(), 100)
                                    ));
                                }
                            }
                        }
                        elines.push(line);
                    }
                    sections.push(elines.join("\n"));
                }
            }

            // --- Evidence Capsules (4-7 crisp, high-signal cards for Situation Ribbon) ---
            if want_projects || want_habits {
                let label = match habits.as_ref() {
                    Some(h) => format!(
                        "WIP {in_progress_count}/{wip_limit} · Health {}/100",
                        h.health_score.overall
                    ),
                    None => format!(
                        "WIP {in_progress_count}/{wip_limit} · {} scoped",
                        scoped_projects.len()
                    ),
                };
                capsules.push(EvidenceCapsuleDto {
                    kind: "portfolio".to_string(),
                    label,
                    detail: daily_focus_items
                        .iter()
                        .take(2)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" | "),
                });
            }

            if want_projects {
                let mut detail_parts: Vec<String> = insights
                    .iter()
                    .take(3)
                    .map(|i| {
                        let br = i.git.branch.as_deref().unwrap_or("n/a");
                        if i.git.dirty {
                            format!("{} ({br}, {} dirty)", i.project.name, i.git.changed_files)
                        } else {
                            format!("{} ({br})", i.project.name)
                        }
                    })
                    .collect();
                if session_summary.unimported_workspaces_count > 0 {
                    detail_parts.push(format!(
                        "+{} unimported workspace(s)",
                        session_summary.unimported_workspaces_count
                    ));
                }
                capsules.push(EvidenceCapsuleDto {
                    kind: "git".to_string(),
                    label: format!(
                        "Projects: {} scoped · {} dirty · {} commits",
                        scoped_projects.len(),
                        dirty_projects_count,
                        total_recent_commits
                    ),
                    detail: if detail_parts.is_empty() {
                        "No tracked repositories in current scope".to_string()
                    } else {
                        detail_parts.join(" · ")
                    },
                });
            }

            if want_sessions || want_habits {
                let (sess_count_label, model_str, client_str) = match habits.as_ref() {
                    Some(h) => (
                        format!("{} (30d)", h.total_sessions_analyzed),
                        h.dominant_model.as_deref().unwrap_or("auto").to_string(),
                        h.dominant_client
                            .map(|c| c.as_str())
                            .unwrap_or("auto")
                            .to_string(),
                    ),
                    None => (
                        format!("{scoped_sessions_total} scoped"),
                        "metadata".to_string(),
                        "multi-client".to_string(),
                    ),
                };
                capsules.push(EvidenceCapsuleDto {
                    kind: "sessions".to_string(),
                    label: format!("Sessions: {sess_count_label} · {model_str}"),
                    detail: format!(
                        "Top client: {client_str} · {scoped_sessions_total} scoped / {} indexed",
                        session_summary.total_sessions_indexed
                    ),
                });
            }

            if want_skills || want_instructions {
                let label = match (ins_audit.as_ref(), skill_audit.as_ref()) {
                    (Some(ins), Some(sk)) => format!(
                        "Rules {}/100 · {} skills ({} drift)",
                        ins.overall_score, sk.total_skills, sk.drift_count
                    ),
                    (Some(ins), None) => format!("Rules {}/100", ins.overall_score),
                    (None, Some(sk)) => {
                        format!("Skills: {} ({} drift)", sk.total_skills, sk.drift_count)
                    }
                    (None, None) => "Parity".to_string(),
                };
                let mut details = Vec::new();
                if let Some(ref ins) = ins_audit {
                    let present = ins.clients.iter().filter(|c| c.exists).count();
                    details.push(format!("{present}/{} clients", ins.clients.len()));
                }
                if let Some(ref sk) = skill_audit {
                    details.push(format!(
                        "{} unused · ~{} boot tok",
                        sk.unused_skills, sk.total_description_tokens
                    ));
                }
                capsules.push(EvidenceCapsuleDto {
                    kind: "parity".to_string(),
                    label,
                    detail: details.join(" · "),
                });
            }

            if want_projects {
                let hygiene_detail = if hygiene_items.is_empty() {
                    format!(
                        "All scoped repos clean & pushed · {} inbox idea(s)",
                        inbox_ideas.len()
                    )
                } else {
                    hygiene_items
                        .iter()
                        .take(3)
                        .map(|i| {
                            if i.git.dirty {
                                format!("{} ({} dirty)", i.project.name, i.git.changed_files)
                            } else if i.git.unpushed_commits > 0 {
                                format!("{} ({} unpushed)", i.project.name, i.git.unpushed_commits)
                            } else {
                                format!("{} (stalled {}d)", i.project.name, i.project.stale_days)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                capsules.push(EvidenceCapsuleDto {
                    kind: "hygiene".to_string(),
                    label: format!(
                        "Hygiene: {} alert(s) · {} unpushed · {} stalled",
                        hygiene_items.len(),
                        total_unpushed,
                        stalled_count
                    ),
                    detail: hygiene_detail,
                });
            }

            if want_experiences {
                let pinned_count = experiences.iter().filter(|e| e.pinned).count();
                capsules.push(EvidenceCapsuleDto {
                    kind: "experiences".to_string(),
                    label: format!("Experiences: {} ({pinned_count} pinned)", experiences.len()),
                    detail: experiences
                        .first()
                        .map(|e| truncate_chars(&e.title, 80))
                        .unwrap_or_else(|| {
                            "Pin recurring lessons from Advisor runs to enforce rules".to_string()
                        }),
                });
            }
        }
    }

    if let Some(ref extra) = req.extra_query {
        let trimmed = extra.trim();
        if !trimmed.is_empty() {
            sections.push(format!("### User Focus\n{trimmed}"));
        }
    }

    let mut context_markdown = sections.join("\n\n");
    if context_markdown.len() > limits.max_chars {
        let mut cut = limits.max_chars;
        while cut > 0 && !context_markdown.is_char_boundary(cut) {
            cut -= 1;
        }
        context_markdown.truncate(cut);
    }

    let mut hasher = Sha256::new();
    hasher.update(b"advisor-ctx-v2\0");
    hasher.update(scenario.as_bytes());
    hasher.update(b"\0");
    hasher.update(normalized_target_id.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(budget_mode.as_bytes());
    hasher.update(b"\0projects:");
    for pid in &normalized_project_ids {
        hasher.update(pid.as_bytes());
        hasher.update(b",");
    }
    hasher.update(b"\0sections:");
    for sec in &section_filter.normalized {
        hasher.update(sec.as_bytes());
        hasher.update(b",");
    }
    hasher.update(b"\0");
    hasher.update(context_markdown.as_bytes());
    let prompt_fingerprint = hex::encode(hasher.finalize());

    let cached_report = find_report_by_fingerprint(conn, &scenario, &prompt_fingerprint)?;
    let estimated_input_tokens = (context_markdown.len() as u64).div_ceil(4);

    let system_prompt = "You are a strictly READ-ONLY personal engineering workflow advisor. \
        Analyze the supplied metrics, git commits, dirty files, recent AI sessions, and project state concisely. \
        You may inspect the listed scoped repository paths strictly read-only, and MUST NEVER write or modify local files on disk; \
        if proposing edits to code, instructions, or skills, provide clean copyable markdown drafts or unified diffs."
        .to_string();

    Ok(AdvisorContextBundleDto {
        scenario,
        target_id: normalized_target_id,
        budget_mode,
        prompt_fingerprint,
        estimated_input_tokens,
        system_prompt,
        context_markdown,
        evidence_capsules: capsules,
        cached_report,
        project_scope_paths,
        included_projects_count,
    })
}

fn find_report_by_fingerprint(
    conn: &Connection,
    kind: &str,
    fingerprint: &str,
) -> WpResult<Option<AdvisorReportDto>> {
    conn.query_row(
        "SELECT id, report_kind, target_id, title, backend_label, model_id,
                prompt_fingerprint, estimated_input_tokens, content_markdown,
                structured_json, pinned, created_at
         FROM advisor_reports
         WHERE report_kind = ?1 AND prompt_fingerprint = ?2
         ORDER BY created_at DESC LIMIT 1",
        params![kind, fingerprint],
        row_to_report,
    )
    .optional()
    .map_err(Into::into)
}

fn row_to_report(row: &rusqlite::Row<'_>) -> rusqlite::Result<AdvisorReportDto> {
    let est: i64 = row.get(7)?;
    let pinned_i: i64 = row.get(10)?;
    Ok(AdvisorReportDto {
        id: row.get(0)?,
        report_kind: row.get(1)?,
        target_id: row.get(2)?,
        title: row.get(3)?,
        backend_label: row.get(4)?,
        model_id: row.get(5)?,
        prompt_fingerprint: row.get(6)?,
        estimated_input_tokens: est.max(0) as u64,
        content_markdown: row.get(8)?,
        structured_json: row.get(9)?,
        pinned: pinned_i != 0,
        created_at: row.get(11)?,
    })
}

pub fn list_advisor_reports(
    conn: &Connection,
    kind: Option<&str>,
    limit: usize,
) -> WpResult<Vec<AdvisorReportDto>> {
    let clamped = limit.clamp(1, 100) as i64;
    if let Some(k) = kind.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT id, report_kind, target_id, title, backend_label, model_id,
                    prompt_fingerprint, estimated_input_tokens, content_markdown,
                    structured_json, pinned, created_at
             FROM advisor_reports
             WHERE report_kind = ?1
             ORDER BY pinned DESC, created_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![k, clamped], row_to_report)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, report_kind, target_id, title, backend_label, model_id,
                    prompt_fingerprint, estimated_input_tokens, content_markdown,
                    structured_json, pinned, created_at
             FROM advisor_reports
             ORDER BY pinned DESC, created_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![clamped], row_to_report)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

pub fn create_advisor_report(
    conn: &Connection,
    req: CreateAdvisorReportRequest,
) -> WpResult<AdvisorReportDto> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let structured_json = req.structured_json.unwrap_or_else(|| "{}".to_string());
    conn.execute(
        "INSERT INTO advisor_reports
         (id, report_kind, target_id, title, backend_label, model_id, prompt_fingerprint,
          estimated_input_tokens, content_markdown, structured_json, pinned, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            req.report_kind.trim(),
            req.target_id,
            req.title.trim(),
            req.backend_label.trim(),
            req.model_id.trim(),
            req.prompt_fingerprint,
            req.estimated_input_tokens as i64,
            req.content_markdown,
            structured_json,
            i64::from(req.pinned),
            now
        ],
    )?;
    conn.query_row(
        "SELECT id, report_kind, target_id, title, backend_label, model_id,
                prompt_fingerprint, estimated_input_tokens, content_markdown,
                structured_json, pinned, created_at
         FROM advisor_reports WHERE id = ?1",
        [&id],
        row_to_report,
    )
    .map_err(Into::into)
}

pub fn patch_advisor_report(
    conn: &Connection,
    id: &str,
    req: PatchAdvisorReportRequest,
) -> WpResult<AdvisorReportDto> {
    let updated = conn.execute(
        "UPDATE advisor_reports SET pinned = COALESCE(?1, pinned) WHERE id = ?2",
        params![req.pinned.map(i64::from), id],
    )?;
    if updated == 0 {
        return Err(WpError::NotFound(format!(
            "advisor report '{id}' not found"
        )));
    }
    conn.query_row(
        "SELECT id, report_kind, target_id, title, backend_label, model_id,
                prompt_fingerprint, estimated_input_tokens, content_markdown,
                structured_json, pinned, created_at
         FROM advisor_reports WHERE id = ?1",
        [id],
        row_to_report,
    )
    .map_err(Into::into)
}

pub fn delete_advisor_report(conn: &Connection, id: &str) -> WpResult<()> {
    let deleted = conn.execute("DELETE FROM advisor_reports WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(WpError::NotFound(format!(
            "advisor report '{id}' not found"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Conversations & Messages
// ---------------------------------------------------------------------------

pub fn list_advisor_conversations(conn: &Connection) -> WpResult<Vec<AdvisorConversationDto>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.title, c.context_kind, c.context_target_id, c.backend_id,
                c.model_id, c.created_at, c.updated_at,
                (SELECT COUNT(*) FROM advisor_messages m WHERE m.conversation_id = c.id) AS msg_cnt
         FROM advisor_conversations c
         ORDER BY c.updated_at DESC
         LIMIT 50",
    )?;
    let rows = stmt.query_map([], |r| {
        let cnt: i64 = r.get(8)?;
        Ok(AdvisorConversationDto {
            id: r.get(0)?,
            title: r.get(1)?,
            context_kind: r.get(2)?,
            context_target_id: r.get(3)?,
            backend_id: r.get(4)?,
            model_id: r.get(5)?,
            created_at: r.get(6)?,
            updated_at: r.get(7)?,
            message_count: cnt.max(0) as u32,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn create_advisor_conversation(
    conn: &Connection,
    req: CreateAdvisorConversationRequest,
) -> WpResult<AdvisorConversationDto> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let title = if req.title.trim().is_empty() {
        "New Advisor Session".to_string()
    } else {
        req.title.trim().to_string()
    };
    let kind = req
        .context_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("global")
        .to_string();
    conn.execute(
        "INSERT INTO advisor_conversations
         (id, title, context_kind, context_target_id, backend_id, model_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![
            id,
            title,
            kind,
            req.context_target_id,
            req.backend_id,
            req.model_id,
            now
        ],
    )?;
    Ok(AdvisorConversationDto {
        id,
        title,
        context_kind: kind,
        context_target_id: req.context_target_id,
        backend_id: req.backend_id,
        model_id: req.model_id,
        created_at: now.clone(),
        updated_at: now,
        message_count: 0,
    })
}

pub fn delete_advisor_conversation(conn: &Connection, id: &str) -> WpResult<()> {
    let deleted = conn.execute("DELETE FROM advisor_conversations WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(WpError::NotFound(format!(
            "advisor conversation '{id}' not found"
        )));
    }
    Ok(())
}

pub fn list_advisor_messages(
    conn: &Connection,
    conversation_id: &str,
) -> WpResult<Vec<AdvisorMessageDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, conversation_id, role, content, metadata_json, created_at
         FROM advisor_messages
         WHERE conversation_id = ?1
         ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map([conversation_id], |r| {
        Ok(AdvisorMessageDto {
            id: r.get(0)?,
            conversation_id: r.get(1)?,
            role: r.get(2)?,
            content: r.get(3)?,
            metadata_json: r.get(4)?,
            created_at: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn append_advisor_message(
    conn: &Connection,
    conversation_id: &str,
    req: AppendAdvisorMessageRequest,
) -> WpResult<AdvisorMessageDto> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM advisor_conversations WHERE id = ?1",
            [conversation_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(WpError::NotFound(format!(
            "advisor conversation '{conversation_id}' not found"
        )));
    }
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let meta = req.metadata_json.unwrap_or_else(|| "{}".to_string());
    conn.execute(
        "INSERT INTO advisor_messages (id, conversation_id, role, content, metadata_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, conversation_id, req.role.trim(), req.content, meta, now],
    )?;
    conn.execute(
        "UPDATE advisor_conversations SET updated_at = ?1 WHERE id = ?2",
        params![now, conversation_id],
    )?;
    Ok(AdvisorMessageDto {
        id,
        conversation_id: conversation_id.to_string(),
        role: req.role.trim().to_string(),
        content: req.content,
        metadata_json: meta,
        created_at: now,
    })
}

// ---------------------------------------------------------------------------
// Read-Only MCP & Relay Workflow Brief
// ---------------------------------------------------------------------------

pub fn get_workflow_brief(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    input: GetWorkflowBriefInput,
) -> WpResult<GetWorkflowBriefOutput> {
    let habits = compute_workflow_habits_readonly(conn, data_root, roots, stale_days, 30)?;
    let portfolio = build_portfolio_brief(conn, data_root, roots, stale_days)?;

    let mut project_slug = None;
    let mut next_steps = portfolio.daily_focus_items.clone();
    let mut dom_model = habits.dominant_model.clone();
    let mut dom_client = habits.dominant_client.map(|c| c.as_str().to_string());

    if let Some(ref target) = input.project_slug_or_path {
        let clean = target.trim();
        if !clean.is_empty() {
            if let Ok(brief) =
                build_project_advisor_brief(conn, data_root, roots, stale_days, clean)
            {
                project_slug = Some(truncate_chars(&brief.project_slug, 120));
                next_steps = brief.deterministic_next_steps;
                if brief.dominant_model.is_some() {
                    dom_model = brief.dominant_model;
                }
                if let Some(dc) = brief.dominant_client {
                    dom_client = Some(dc.as_str().to_string());
                }
            }
        }
    }
    let next_steps: Vec<String> = next_steps
        .into_iter()
        .take(4)
        .map(|s| truncate_chars(s.trim(), 200))
        .collect();

    let include_experiences = input.include_experiences.unwrap_or(true);
    let pinned_experiences = if include_experiences {
        let mut cards = list_experience_cards(conn, false)?;
        cards.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        cards
            .into_iter()
            .take(3)
            .map(|c| truncate_chars(&format!("{}: {}", c.title.trim(), c.summary.trim()), 220))
            .collect()
    } else {
        Vec::new()
    };

    let include_skill_hints = input.include_skill_hints.unwrap_or(true);
    let skill_hints = if include_skill_hints {
        let audit = compute_skill_audit_overview(conn, data_root, roots)?;
        let mut ranked = audit.skills;
        ranked.sort_by(|a, b| {
            b.usage
                .mentions_30d
                .cmp(&a.usage.mentions_30d)
                .then_with(|| b.composite_score.cmp(&a.composite_score))
        });
        ranked
            .into_iter()
            .take(4)
            .map(|s| {
                truncate_chars(
                    &format!("{} [{}] (30d: {})", s.slug, s.grade, s.usage.mentions_30d),
                    120,
                )
            })
            .collect()
    } else {
        Vec::new()
    };

    let latest_advisor_summary = list_advisor_reports(conn, None, 1)?
        .into_iter()
        .next()
        .map(|r| {
            let line = r
                .content_markdown
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or(r.title.trim());
            truncate_chars(line, 240)
        });

    let wip_summary = truncate_chars(
        &format!(
            "{}/{} active ({}) · {} stalled",
            portfolio.wip_health.in_progress_count,
            portfolio.wip_health.recommended_wip_limit,
            portfolio.wip_health.overload_level,
            portfolio.wip_health.stalled_count
        ),
        160,
    );

    Ok(GetWorkflowBriefOutput {
        health_score: habits.health_score.overall,
        dominant_client: dom_client.map(|c| truncate_chars(&c, 64)),
        dominant_model: dom_model.map(|m| truncate_chars(&m, 120)),
        wip_summary,
        project_slug,
        next_steps,
        pinned_experiences,
        skill_hints,
        latest_advisor_summary,
        generated_at: Utc::now().to_rfc3339(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use tempfile::TempDir;

    use super::{recent_dirty_files, recent_git_commits};
    use crate::db::open_connection;

    fn run_git(repo: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .expect("git must be installed for tests");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn recent_git_commits_and_dirty_files_are_readonly_and_bounded() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("demo-repo");
        std::fs::create_dir_all(&repo).unwrap();

        // Non-git and nonexistent paths gracefully return empty vectors.
        assert!(recent_git_commits(&repo, 5).is_empty());
        assert!(recent_dirty_files(&repo, 5).is_empty());
        assert!(recent_git_commits(&tmp.path().join("missing-dir"), 5).is_empty());
        assert!(recent_dirty_files(&tmp.path().join("missing-dir"), 5).is_empty());

        run_git(&repo, &["init", "-b", "main"]);
        run_git(&repo, &["config", "user.email", "dev@example.com"]);
        run_git(&repo, &["config", "user.name", "Dev"]);

        for i in 1..=4 {
            std::fs::write(repo.join(format!("file_{i}.txt")), format!("v{i}\n")).unwrap();
            run_git(&repo, &["add", "."]);
            run_git(&repo, &["commit", "-m", &format!("feat: step {i}")]);
        }

        // Create 3 dirty files (1 modified, 2 untracked).
        std::fs::write(repo.join("file_1.txt"), "modified content\n").unwrap();
        std::fs::write(repo.join("untracked_a.txt"), "a\n").unwrap();
        std::fs::write(repo.join("untracked_b.txt"), "b\n").unwrap();

        let commits = recent_git_commits(&repo, 3);
        assert_eq!(commits.len(), 3);
        assert!(commits[0].contains("feat: step 4"), "got {:?}", commits);
        assert!(commits[1].contains("feat: step 3"), "got {:?}", commits);
        assert!(commits[2].contains("feat: step 2"), "got {:?}", commits);

        let dirty = recent_dirty_files(&repo, 2);
        assert_eq!(dirty.len(), 2, "must cap dirty files to limit: {:?}", dirty);
        let dirty_all = recent_dirty_files(&repo, 10);
        assert_eq!(dirty_all.len(), 3, "got {:?}", dirty_all);
        assert!(dirty_all.iter().any(|l| l.contains("file_1.txt")));
        assert!(dirty_all.iter().any(|l| l.contains("untracked_a.txt")));
    }

    #[test]
    fn session_digest_queries_use_covering_index_without_body_scan() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();

        let plan_scan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT client, workspace_path, session_updated_at, source_mtime, source_path
                 FROM sessions",
                [],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            plan_scan.contains("COVERING INDEX idx_sessions_workspace_stats"),
            "expected covering index idx_sessions_workspace_stats, got: {plan_scan}"
        );

        let plan_point: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT title, primary_model, COALESCE(session_updated_at, indexed_at), message_count
                 FROM sessions
                 WHERE source_path = ?1",
                ["dummy.jsonl"],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            plan_point.contains("SEARCH sessions USING INDEX"),
            "expected indexed point lookup by source_path, got: {plan_point}"
        );
    }
}
