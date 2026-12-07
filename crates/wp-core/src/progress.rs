use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::github::{GitHubPrSummaryDto, GitHubRepoSnapshotDto};
use crate::dto::progress::{
    AchievementItemDto, AchievementKind, ApplyMilestoneTemplateRequest, ChecklistProgressDto,
    CreateMilestoneRequest, GitProgressMetaDto, GlobalAchievementItemDto, GlobalShippedPulseDto,
    MilestoneStatus, ProgressFactorDto, ProjectMilestoneDto, ProjectProgressDetailDto,
    ProjectProgressSummaryDto, ShippedPulseStatsDto, UpdateMilestoneRequest,
};
use crate::dto::projects::ProjectDto;
use crate::error::{WpError, WpResult};
use crate::git::configure_background_command;
use crate::github::{get_cached_github_repo_snapshot, list_cached_github_repos};
use crate::handoffs::row_to_handoff_dto;
use crate::projects::{list_projects, normalize_path_key, resolve_project, to_summary_ref};

const MAX_MILESTONE_TITLE_CHARS: usize = 120;
const MAX_MILESTONE_DESC_CHARS: usize = 500;
const LOCAL_SCAN_TTL_SECS: u64 = 30;
const CHECKLIST_MAX_BYTES: usize = 64 * 1024;
const CHECKLIST_CANDIDATES: [&str; 6] = [
    "ROADMAP.md",
    "TODO.md",
    "PLAN.md",
    "TASKS.md",
    "CHECKLIST.md",
    "README.md",
];

#[derive(Debug, Clone)]
struct CachedLocalScan {
    scanned_at: Instant,
    git_meta: GitProgressMetaDto,
    git_achievements: Vec<AchievementItemDto>,
    checklist: Option<ChecklistProgressDto>,
}

static LOCAL_SCAN_CACHE: OnceLock<Mutex<HashMap<String, CachedLocalScan>>> = OnceLock::new();

fn local_cache() -> &'static Mutex<HashMap<String, CachedLocalScan>> {
    LOCAL_SCAN_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn validate_milestone_title(raw: &str) -> WpResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_MILESTONE_TITLE_CHARS {
        return Err(WpError::Validation(format!(
            "milestone title must be 1..={MAX_MILESTONE_TITLE_CHARS} characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_milestone_desc(raw: Option<String>) -> WpResult<Option<String>> {
    let Some(s) = raw else {
        return Ok(None);
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_MILESTONE_DESC_CHARS {
        return Err(WpError::Validation(format!(
            "milestone description cannot exceed {MAX_MILESTONE_DESC_CHARS} characters"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn row_to_milestone_dto(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectMilestoneDto> {
    let st_str: String = row.get(4)?;
    let status = MilestoneStatus::from_db_str(&st_str).unwrap_or(MilestoneStatus::Todo);
    Ok(ProjectMilestoneDto {
        id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        status,
        sort_order: row.get(5)?,
        completed_at: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

pub fn list_project_milestones_by_id(
    conn: &Connection,
    project_id: &str,
) -> WpResult<Vec<ProjectMilestoneDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, title, description, status, sort_order, completed_at, created_at, updated_at
         FROM project_milestones
         WHERE project_id = ?1
         ORDER BY sort_order ASC, created_at ASC, id ASC",
    )?;
    let rows = stmt.query_map([project_id], row_to_milestone_dto)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn list_project_milestones(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
) -> WpResult<Vec<ProjectMilestoneDto>> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    list_project_milestones_by_id(conn, &project.id)
}

pub fn create_project_milestone(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    req: CreateMilestoneRequest,
) -> WpResult<ProjectMilestoneDto> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let title = validate_milestone_title(&req.title)?;
    let description = validate_milestone_desc(req.description)?;
    let status = req.status.unwrap_or(MilestoneStatus::Todo);
    let now = Utc::now().to_rfc3339();
    let completed_at = if status == MilestoneStatus::Done {
        Some(now.clone())
    } else {
        None
    };

    let sort_order = match req.sort_order {
        Some(o) => o,
        None => {
            let max_order: Option<i64> = conn
                .query_row(
                    "SELECT MAX(sort_order) FROM project_milestones WHERE project_id = ?1",
                    [&project.id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            max_order.unwrap_or(-1) + 1
        }
    };

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO project_milestones
            (id, project_id, title, description, status, sort_order, completed_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            project.id,
            title,
            description,
            status.as_db_str(),
            sort_order,
            completed_at,
            now,
            now
        ],
    )?;

    if status == MilestoneStatus::Done {
        conn.execute(
            "UPDATE projects SET last_activity_at = ?1, updated_at = ?1 WHERE id = ?2",
            params![now, project.id],
        )?;
    }

    get_milestone_by_id(conn, &id)
}

fn get_milestone_by_id(conn: &Connection, id: &str) -> WpResult<ProjectMilestoneDto> {
    conn.query_row(
        "SELECT id, project_id, title, description, status, sort_order, completed_at, created_at, updated_at
         FROM project_milestones WHERE id = ?1",
        [id],
        row_to_milestone_dto,
    )
    .optional()?
    .ok_or_else(|| WpError::NotFound(format!("milestone not found: {id}")))
}

pub fn update_project_milestone(
    conn: &Connection,
    milestone_id: &str,
    req: UpdateMilestoneRequest,
) -> WpResult<ProjectMilestoneDto> {
    let existing = get_milestone_by_id(conn, milestone_id)?;
    let next_title = match req.title {
        Some(t) => validate_milestone_title(&t)?,
        None => existing.title.clone(),
    };
    let next_desc = match req.description {
        Some(d) => validate_milestone_desc(Some(d))?,
        None => existing.description.clone(),
    };
    let next_status = req.status.unwrap_or(existing.status);
    let next_order = req.sort_order.unwrap_or(existing.sort_order);
    let now = Utc::now().to_rfc3339();
    let next_completed = match (existing.status, next_status) {
        (_, MilestoneStatus::Done) => existing.completed_at.or_else(|| Some(now.clone())),
        _ => None,
    };

    conn.execute(
        "UPDATE project_milestones
         SET title = ?1, description = ?2, status = ?3, sort_order = ?4, completed_at = ?5, updated_at = ?6
         WHERE id = ?7",
        params![
            next_title,
            next_desc,
            next_status.as_db_str(),
            next_order,
            next_completed,
            now,
            existing.id
        ],
    )?;

    if existing.status != MilestoneStatus::Done && next_status == MilestoneStatus::Done {
        conn.execute(
            "UPDATE projects SET last_activity_at = ?1, updated_at = ?1 WHERE id = ?2",
            params![now, existing.project_id],
        )?;
    }

    get_milestone_by_id(conn, &existing.id)
}

pub fn delete_project_milestone(conn: &Connection, milestone_id: &str) -> WpResult<()> {
    let affected = conn.execute(
        "DELETE FROM project_milestones WHERE id = ?1",
        [milestone_id],
    )?;
    if affected == 0 {
        return Err(WpError::NotFound(format!(
            "milestone not found: {milestone_id}"
        )));
    }
    Ok(())
}

pub fn apply_milestone_template(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    req: ApplyMilestoneTemplateRequest,
) -> WpResult<Vec<ProjectMilestoneDto>> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let titles: &[&str] = match req.template.trim().to_ascii_lowercase().as_str() {
        "engineering" | "dev" | "code" => {
            &["方案设计", "原型搭建", "核心实现", "联调测试", "发布上线"]
        }
        "research" | "paper" | "academic" => {
            &["选题调研", "实验设计", "实验跑数", "论文撰写", "投稿修订"]
        }
        "content" | "creative" | "video" | "writing" => {
            &["大纲立意", "素材收集", "初稿完成", "精修润色", "成稿发布"]
        }
        other => {
            return Err(WpError::Validation(format!(
                "unsupported milestone template '{other}' (expected engineering, research, or content)"
            )));
        }
    };

    let existing = list_project_milestones_by_id(conn, &project.id)?;
    let existing_titles: HashSet<String> = existing.iter().map(|m| m.title.clone()).collect();
    let mut next_order = existing.iter().map(|m| m.sort_order).max().unwrap_or(-1) + 1;
    let now = Utc::now().to_rfc3339();

    for title in titles {
        if existing_titles.contains(*title) {
            continue;
        }
        let id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO project_milestones
                (id, project_id, title, description, status, sort_order, completed_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, NULL, 'todo', ?4, NULL, ?5, ?5)",
            params![id, project.id, title, next_order, now],
        )?;
        next_order += 1;
    }

    list_project_milestones_by_id(conn, &project.id)
}

fn run_git_text(repo: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    configure_background_command(&mut cmd);
    cmd.arg("-C")
        .arg(repo)
        .arg("-c")
        .arg("core.quotePath=false")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn is_safe_slug_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

pub(crate) fn parse_github_owner_repo(remote_url: &str) -> Option<String> {
    let raw = remote_url.trim();
    if raw.is_empty() {
        return None;
    }

    let path_part = if let Some(rest) = raw.strip_prefix("git@github.com:") {
        rest
    } else if let Some(rest) = raw.strip_prefix("ssh://git@github.com/") {
        rest
    } else {
        let idx = raw.find("github.com/")?;
        &raw[idx + "github.com/".len()..]
    };

    let clean = path_part.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = clean.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if is_safe_slug_part(owner) && is_safe_slug_part(repo) {
        Some(format!("{owner}/{repo}"))
    } else {
        None
    }
}

fn parse_merge_pr_subject_and_body(subject: &str, body: &str) -> Option<(u64, String)> {
    // 1. Standard GitHub merge commit: "Merge pull request #123 from org/branch"
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(num) = digits.parse::<u64>() {
            let body_title = body
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| subject.to_string());
            return Some((num, body_title));
        }
    }

    // 2. Squash merge commit: "feat: support batch export (#42)"
    let trimmed = subject.trim();
    if let Some(stripped) = trimmed.strip_suffix(')') {
        if let Some(open_idx) = stripped.rfind("(#") {
            let num_str = &stripped[open_idx + 2..];
            if !num_str.is_empty() && num_str.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(num) = num_str.parse::<u64>() {
                    let clean_title = trimmed[..open_idx].trim();
                    let title = if clean_title.is_empty() {
                        trimmed.to_string()
                    } else {
                        clean_title.to_string()
                    };
                    return Some((num, title));
                }
            }
        }
    }

    None
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedConventionalCommit {
    kind_key: &'static str,
    scope: Option<String>,
    title: String,
    is_highlight: bool,
}

fn parse_conventional_commit(subject: &str) -> Option<ParsedConventionalCommit> {
    let trimmed = subject.trim();
    let colon_idx = trimmed.find(':')?;
    if colon_idx == 0 || colon_idx > 32 {
        return None;
    }
    let prefix = &trimmed[..colon_idx];
    let title = trimmed[colon_idx + 1..].trim();
    if title.is_empty() {
        return None;
    }

    let prefix_no_bang = prefix.strip_suffix('!').unwrap_or(prefix);
    let (raw_type, scope) = if let Some(lp) = prefix_no_bang.find('(') {
        if !prefix_no_bang.ends_with(')') {
            return None;
        }
        let t = &prefix_no_bang[..lp];
        let s = prefix_no_bang[lp + 1..prefix_no_bang.len() - 1].trim();
        (
            t,
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            },
        )
    } else {
        (prefix_no_bang, None)
    };

    let lower_type = raw_type.to_ascii_lowercase();
    let (kind_key, is_highlight) = match lower_type.as_str() {
        "feat" => ("feat", true),
        "perf" => ("perf", true),
        "refactor" => ("refactor", false),
        "fix" => ("fix", false),
        _ => return None,
    };

    Some(ParsedConventionalCommit {
        kind_key,
        scope,
        title: title.to_string(),
        is_highlight,
    })
}

pub(crate) fn scan_markdown_checklist(dir: &Path) -> Option<ChecklistProgressDto> {
    if !dir.is_dir() {
        return None;
    }
    for name in CHECKLIST_CANDIDATES {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        let Ok(mut file) = File::open(&path) else {
            continue;
        };
        let mut buf = vec![0u8; CHECKLIST_MAX_BYTES];
        let Ok(n) = file.read(&mut buf) else {
            continue;
        };
        let text = String::from_utf8_lossy(&buf[..n]);
        let mut done = 0usize;
        let mut total = 0usize;
        let mut recent_done = Vec::new();

        for line in text.lines() {
            let trimmed = line.trim_start();
            let rest_and_done = if let Some(r) = trimmed
                .strip_prefix("- [x] ")
                .or_else(|| trimmed.strip_prefix("- [X] "))
                .or_else(|| trimmed.strip_prefix("* [x] "))
                .or_else(|| trimmed.strip_prefix("* [X] "))
            {
                Some((r, true))
            } else {
                trimmed
                    .strip_prefix("- [ ] ")
                    .or_else(|| trimmed.strip_prefix("* [ ] "))
                    .map(|r| (r, false))
            };

            if let Some((item_text, is_done)) = rest_and_done {
                let clean = item_text.trim();
                if clean.is_empty() {
                    continue;
                }
                total += 1;
                if is_done {
                    done += 1;
                    if recent_done.len() < 5 {
                        recent_done.push(clean.chars().take(80).collect());
                    }
                }
            }
        }

        if total > 0 {
            return Some(ChecklistProgressDto {
                file_name: name.to_string(),
                done,
                total,
                recent_done,
            });
        }
    }
    None
}

fn scan_local_repo(repo_path: &Path, force_refresh: bool) -> CachedLocalScan {
    let key = normalize_path_key(&repo_path.to_string_lossy());
    if !force_refresh {
        if let Ok(guard) = local_cache().lock() {
            if let Some(hit) = guard.get(&key) {
                if hit.scanned_at.elapsed() < StdDuration::from_secs(LOCAL_SCAN_TTL_SECS) {
                    return hit.clone();
                }
            }
        }
    }

    let checklist = scan_markdown_checklist(repo_path);
    let mut git_meta = GitProgressMetaDto {
        gh_status: "none".to_string(),
        ..Default::default()
    };
    let mut achievements: Vec<AchievementItemDto> = Vec::new();

    let is_git = run_git_text(repo_path, &["rev-parse", "--is-inside-work-tree"])
        .is_some_and(|out| out.trim() == "true");

    if is_git {
        git_meta.is_git_repo = true;
        git_meta.branch = run_git_text(repo_path, &["symbolic-ref", "--short", "HEAD"])
            .or_else(|| run_git_text(repo_path, &["rev-parse", "--abbrev-ref", "HEAD"]))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "HEAD");

        git_meta.head_short = run_git_text(repo_path, &["rev-parse", "--short", "HEAD"])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        git_meta.github_repo = run_git_text(repo_path, &["remote", "get-url", "origin"])
            .and_then(|u| parse_github_owner_repo(&u));

        if let Some(cnt_str) = run_git_text(repo_path, &["rev-list", "--count", "HEAD"]) {
            git_meta.total_commits = cnt_str.trim().parse::<usize>().unwrap_or(0);
        }

        if let Some(cnt_14_str) = run_git_text(
            repo_path,
            &["rev-list", "--count", "--since=14 days ago", "HEAD"],
        ) {
            git_meta.commits_14d = cnt_14_str.trim().parse::<usize>().unwrap_or(0);
        }

        // Parse tags / releases
        if let Some(tags_raw) = run_git_text(
            repo_path,
            &[
                "for-each-ref",
                "--sort=-creatordate",
                "--count=12",
                "--format=%(refname:short)\t%(creatordate:iso-strict)\t%(subject)",
                "refs/tags",
            ],
        ) {
            for line in tags_raw.lines() {
                let mut cols = line.splitn(3, '\t');
                let tag = cols.next().unwrap_or("").trim();
                let ts = cols.next().unwrap_or("").trim();
                let subj = cols.next().unwrap_or("").trim();
                if tag.is_empty() || ts.is_empty() {
                    continue;
                }
                if git_meta.latest_tag.is_none() {
                    git_meta.latest_tag = Some(tag.to_string());
                }
                let title = if subj.is_empty() || subj == tag {
                    format!("Release {tag}")
                } else {
                    subj.chars().take(110).collect()
                };
                achievements.push(AchievementItemDto {
                    id: format!("tag:{tag}"),
                    kind: AchievementKind::Release,
                    title,
                    badge: Some(tag.to_string()),
                    scope: None,
                    url: git_meta
                        .github_repo
                        .as_ref()
                        .map(|r| format!("https://github.com/{r}/releases/tag/{tag}")),
                    additions: None,
                    deletions: None,
                    timestamp: ts.to_string(),
                    source: "local_git".to_string(),
                });
            }
        }

        // Parse recent commits for PR merges & conventional feature commits
        if let Some(log_raw) = run_git_text(
            repo_path,
            &[
                "log",
                "-n",
                "60",
                "--date=iso-strict",
                "--format=%H\x1f%h\x1f%aI\x1f%s\x1f%b\x1e",
            ],
        ) {
            let mut pr_count = 0usize;
            let mut fallback_fixes: Vec<AchievementItemDto> = Vec::new();
            let mut highlight_count = 0usize;

            for rec in log_raw.split('\x1e') {
                let rec = rec.trim();
                if rec.is_empty() {
                    continue;
                }
                let fields: Vec<&str> = rec.splitn(5, '\x1f').collect();
                if fields.len() < 4 {
                    continue;
                }
                let sha = fields[0].trim();
                let short_sha = fields[1].trim();
                let ts = fields[2].trim();
                let subj = fields[3].trim();
                let body = fields.get(4).copied().unwrap_or("");
                if sha.is_empty() || ts.is_empty() || subj.is_empty() {
                    continue;
                }

                if let Some((pr_num, pr_title)) = parse_merge_pr_subject_and_body(subj, body) {
                    pr_count += 1;
                    achievements.push(AchievementItemDto {
                        id: format!("pr:{pr_num}"),
                        kind: AchievementKind::PrMerged,
                        title: pr_title.chars().take(120).collect(),
                        badge: Some(format!("#{pr_num}")),
                        scope: None,
                        url: git_meta
                            .github_repo
                            .as_ref()
                            .map(|r| format!("https://github.com/{r}/pull/{pr_num}")),
                        additions: None,
                        deletions: None,
                        timestamp: ts.to_string(),
                        source: "local_git".to_string(),
                    });
                    continue;
                }

                if let Some(conv) = parse_conventional_commit(subj) {
                    if conv.is_highlight {
                        highlight_count += 1;
                        achievements.push(AchievementItemDto {
                            id: format!("commit:{short_sha}"),
                            kind: AchievementKind::FeatureCommit,
                            title: conv.title.chars().take(120).collect(),
                            badge: Some(conv.kind_key.to_string()),
                            scope: conv.scope,
                            url: None,
                            additions: None,
                            deletions: None,
                            timestamp: ts.to_string(),
                            source: "local_git".to_string(),
                        });
                    } else if fallback_fixes.len() < 6 {
                        fallback_fixes.push(AchievementItemDto {
                            id: format!("commit:{short_sha}"),
                            kind: AchievementKind::FeatureCommit,
                            title: conv.title.chars().take(120).collect(),
                            badge: Some(conv.kind_key.to_string()),
                            scope: conv.scope,
                            url: None,
                            additions: None,
                            deletions: None,
                            timestamp: ts.to_string(),
                            source: "local_git".to_string(),
                        });
                    }
                }
            }

            if pr_count == 0 && highlight_count == 0 && !fallback_fixes.is_empty() {
                achievements.extend(fallback_fixes);
            }
            git_meta.merged_pr_count = pr_count;
        }

        if git_meta.github_repo.is_some() {
            git_meta.gh_status = "ready".to_string();
        }
    }

    let scanned = CachedLocalScan {
        scanned_at: Instant::now(),
        git_meta,
        git_achievements: achievements,
        checklist,
    };
    if let Ok(mut guard) = local_cache().lock() {
        guard.insert(key, scanned.clone());
    }
    scanned
}

fn snapshot_to_achievements(snap: &GitHubRepoSnapshotDto) -> Vec<AchievementItemDto> {
    let mut out = Vec::new();
    for pr in &snap.prs {
        if pr.merged {
            let Some(ts) = pr
                .merged_at
                .as_deref()
                .or(Some(pr.updated_at.as_str()))
                .filter(|s| !s.trim().is_empty())
            else {
                continue;
            };
            out.push(AchievementItemDto {
                id: format!("pr:{}", pr.number),
                kind: AchievementKind::PrMerged,
                title: pr.title.trim().chars().take(120).collect(),
                badge: Some(format!("#{}", pr.number)),
                scope: pr.head_ref.clone(),
                url: Some(pr.html_url.clone()),
                additions: None,
                deletions: None,
                timestamp: ts.to_string(),
                source: "github_api".to_string(),
            });
        } else if pr.state.eq_ignore_ascii_case("open") {
            let ts = if !pr.updated_at.trim().is_empty() {
                pr.updated_at.as_str()
            } else if !pr.created_at.trim().is_empty() {
                pr.created_at.as_str()
            } else {
                continue;
            };
            out.push(AchievementItemDto {
                id: format!("pr_open:{}", pr.number),
                kind: AchievementKind::PrOpen,
                title: pr.title.trim().chars().take(120).collect(),
                badge: Some(format!("#{}", pr.number)),
                scope: if pr.draft {
                    Some("draft".to_string())
                } else {
                    pr.head_ref.clone()
                },
                url: Some(pr.html_url.clone()),
                additions: None,
                deletions: None,
                timestamp: ts.to_string(),
                source: "github_api".to_string(),
            });
        }
    }
    for rel in &snap.releases {
        let Some(ts) = rel.published_at.as_deref().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let title = rel
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("Release {}", rel.tag_name));
        out.push(AchievementItemDto {
            id: format!("tag:{}", rel.tag_name),
            kind: AchievementKind::Release,
            title: title.chars().take(120).collect(),
            badge: Some(rel.tag_name.clone()),
            scope: None,
            url: Some(rel.html_url.clone()),
            additions: None,
            deletions: None,
            timestamp: ts.to_string(),
            source: "github_api".to_string(),
        });
    }
    out
}

fn pr_open_count(prs: &[GitHubPrSummaryDto]) -> usize {
    prs.iter()
        .filter(|p| p.state.eq_ignore_ascii_case("open") && !p.merged)
        .count()
}

fn build_composite_progress(
    project: &ProjectDto,
    git_meta: &GitProgressMetaDto,
    snap: Option<&GitHubRepoSnapshotDto>,
) -> (String, String, u8, String, Vec<ProgressFactorDto>) {
    struct RawFactor {
        label: String,
        base_weight: u32,
        ratio: f64,
        detail: String,
    }

    let mut raw: Vec<RawFactor> = Vec::new();
    let mut is_github = false;

    if let Some(s) = snap {
        is_github = true;
        let issue_total = s.open_issues_count + s.closed_issues_count;
        if issue_total > 0 {
            raw.push(RawFactor {
                label: "Issue 闭环率".to_string(),
                base_weight: 35,
                ratio: (s.closed_issues_count as f64) / (issue_total as f64),
                detail: format!("{}/{} 已关闭", s.closed_issues_count, issue_total),
            });
        }
        let pr_total = s.open_prs_count + s.merged_prs_count;
        if pr_total > 0 {
            raw.push(RawFactor {
                label: "PR 合并率".to_string(),
                base_weight: 35,
                ratio: (s.merged_prs_count as f64) / (pr_total as f64),
                detail: format!("{} 合并 / {} 进行中", s.merged_prs_count, s.open_prs_count),
            });
        }
        let recent_push = s.repo.pushed_at.as_ref().is_some_and(|ts| {
            DateTime::parse_from_rfc3339(ts)
                .map(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_days() <= 14)
                .unwrap_or(false)
        });
        let (rel_ratio, rel_detail) = if let Some(rel) = s.releases.first() {
            (1.0, format!("已发布 {}", rel.tag_name))
        } else if let Some(ref tag) = git_meta.latest_tag {
            (1.0, format!("标签 {tag}"))
        } else if recent_push || git_meta.commits_14d > 0 {
            (0.45, "近 14 天有持续提交，尚无版本发布".to_string())
        } else {
            (0.10, "尚无 Release 与近期推送".to_string())
        };
        raw.push(RawFactor {
            label: "版本与交付".to_string(),
            base_weight: 15,
            ratio: rel_ratio,
            detail: rel_detail,
        });

        if let Some(latest_ci) = s.ci_runs.first() {
            let conc = latest_ci
                .conclusion
                .as_deref()
                .unwrap_or(latest_ci.status.as_str());
            let (ci_ratio, ci_detail) = match conc {
                "success" => (1.0, format!("{} 通过", latest_ci.name)),
                "in_progress" | "queued" => (0.5, format!("{} 运行中", latest_ci.name)),
                other => (0.2, format!("{} ({other})", latest_ci.name)),
            };
            raw.push(RawFactor {
                label: "CI 健康门禁".to_string(),
                base_weight: 15,
                ratio: ci_ratio,
                detail: ci_detail,
            });
        }
    } else if git_meta.is_git_repo {
        if git_meta.merged_pr_count > 0 {
            raw.push(RawFactor {
                label: "PR 合并记录".to_string(),
                base_weight: 50,
                ratio: 1.0,
                detail: format!("本地识别 {} 个已合并 PR", git_meta.merged_pr_count),
            });
        }
        let (rel_ratio, rel_detail) = if let Some(ref tag) = git_meta.latest_tag {
            (1.0, format!("标签 {tag}"))
        } else if git_meta.commits_14d > 0 {
            (0.45, format!("近 14 天 {} 次提交", git_meta.commits_14d))
        } else if git_meta.total_commits > 0 {
            (0.25, format!("累计 {} 次提交", git_meta.total_commits))
        } else {
            (0.05, "空仓库".to_string())
        };
        raw.push(RawFactor {
            label: "版本与提交活跃".to_string(),
            base_weight: 50,
            ratio: rel_ratio,
            detail: rel_detail,
        });
    }

    let base_sum: u32 = raw.iter().map(|r| r.base_weight).sum::<u32>().max(1);
    let mut normalized_weights: Vec<u8> = raw
        .iter()
        .map(|r| ((r.base_weight * 100) / base_sum) as u8)
        .collect();
    let current_sum: u8 = normalized_weights.iter().sum();
    if let Some((max_idx, _)) = normalized_weights
        .iter()
        .enumerate()
        .max_by_key(|(_, w)| *w)
    {
        normalized_weights[max_idx] =
            normalized_weights[max_idx].saturating_add(100u8.saturating_sub(current_sum));
    }

    let mut breakdown = Vec::with_capacity(raw.len());
    let mut earned_sum = 0u16;
    for (r, w) in raw.into_iter().zip(normalized_weights) {
        let earned = ((w as f64) * r.ratio).round().clamp(0.0, w as f64) as u8;
        earned_sum += earned as u16;
        breakdown.push(ProgressFactorDto {
            label: r.label,
            weight: w,
            earned,
            detail: r.detail,
        });
    }
    let pct = earned_sum.min(100) as u8;

    let stage_label = if let Some(s) = snap {
        s.releases
            .first()
            .map(|r| r.tag_name.clone())
            .or_else(|| {
                if s.open_prs_count > 0 {
                    Some(format!("{} PR 进行中", s.open_prs_count))
                } else if s.open_issues_count > 0 {
                    Some(format!("{} Issue 待处理", s.open_issues_count))
                } else {
                    Some(s.repo.default_branch.clone())
                }
            })
            .unwrap_or_else(|| "GitHub".to_string())
    } else {
        git_meta
            .latest_tag
            .clone()
            .or_else(|| {
                if git_meta.merged_pr_count > 0 {
                    Some(format!("{} PR", git_meta.merged_pr_count))
                } else {
                    None
                }
            })
            .or_else(|| git_meta.branch.clone())
            .unwrap_or_else(|| match project.status {
                ProjectStatus::InProgress => "Git 进行中".to_string(),
                _ => "Git".to_string(),
            })
    };

    let source = if is_github {
        "github_composite"
    } else {
        "git_composite"
    }
    .to_string();
    let rule_label = if is_github {
        "GitHub 客观闭环综合规则"
    } else {
        "本地 Git 提交与标签规则"
    }
    .to_string();

    (source, rule_label, pct, stage_label, breakdown)
}

fn list_recent_handoffs_for_progress(
    conn: &Connection,
    project_id: &str,
    limit: usize,
) -> WpResult<Vec<AchievementItemDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, client_source, summary_lines_json, decision, next_action, created_at
         FROM handoffs
         WHERE project_id = ?1
         ORDER BY created_at DESC, id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![project_id, limit as i64], row_to_handoff_dto)?;
    let mut out = Vec::new();
    for item in rows {
        let h = item?;
        let summary = h
            .summary_lines
            .first()
            .map(String::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if summary.is_empty() {
            continue;
        }
        out.push(AchievementItemDto {
            id: format!("handoff:{}", h.id),
            kind: AchievementKind::Handoff,
            title: summary.chars().take(120).collect(),
            badge: Some(client_short_label(h.client_source).to_string()),
            scope: None,
            url: None,
            additions: None,
            deletions: None,
            timestamp: h.created_at,
            source: "handoff".to_string(),
        });
    }
    Ok(out)
}

fn client_short_label(c: ClientSource) -> &'static str {
    match c {
        ClientSource::Antigravity => "Antigravity",
        ClientSource::Codex => "ChatGPT",
        ClientSource::Claude => "Claude",
        ClientSource::Cindy => "Cindy",
        ClientSource::T3 => "T3",
        ClientSource::Manual => "手动",
    }
}

fn milestone_to_achievement(m: &ProjectMilestoneDto) -> Option<AchievementItemDto> {
    if m.status != MilestoneStatus::Done {
        return None;
    }
    let ts = m
        .completed_at
        .clone()
        .unwrap_or_else(|| m.updated_at.clone());
    Some(AchievementItemDto {
        id: format!("milestone:{}", m.id),
        kind: AchievementKind::MilestoneDone,
        title: m.title.clone(),
        badge: Some("里程碑".to_string()),
        scope: None,
        url: None,
        additions: None,
        deletions: None,
        timestamp: ts,
        source: "milestone".to_string(),
    })
}

fn parse_rfc3339_sort_key(raw: &str) -> i64 {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn merge_achievements(
    milestones: &[ProjectMilestoneDto],
    git_local: Vec<AchievementItemDto>,
    gh_items: Vec<AchievementItemDto>,
    handoffs: Vec<AchievementItemDto>,
) -> Vec<AchievementItemDto> {
    let mut map: BTreeMap<String, AchievementItemDto> = BTreeMap::new();
    for item in git_local {
        map.insert(item.id.clone(), item);
    }
    for item in gh_items {
        // GitHub metadata supersedes local git commit/tag parse for the same ID
        map.insert(item.id.clone(), item);
    }
    for m in milestones {
        if let Some(item) = milestone_to_achievement(m) {
            map.insert(item.id.clone(), item);
        }
    }
    for h in handoffs {
        map.insert(h.id.clone(), h);
    }

    let mut out: Vec<AchievementItemDto> = map.into_values().collect();
    out.sort_by(|a, b| {
        parse_rfc3339_sort_key(&b.timestamp)
            .cmp(&parse_rfc3339_sort_key(&a.timestamp))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

fn build_project_progress_bundle(
    conn: &Connection,
    project: &ProjectDto,
    milestones: Vec<ProjectMilestoneDto>,
    handoffs: Vec<AchievementItemDto>,
    force_refresh: bool,
    cached_stars: Option<&HashMap<String, u32>>,
) -> (
    ProjectProgressSummaryDto,
    Vec<ProjectMilestoneDto>,
    Vec<AchievementItemDto>,
    Option<GitHubRepoSnapshotDto>,
) {
    let local = project
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .filter(|p| p.exists())
        .map(|p| scan_local_repo(p, force_refresh))
        .unwrap_or(CachedLocalScan {
            scanned_at: Instant::now(),
            git_meta: GitProgressMetaDto {
                gh_status: "none".to_string(),
                ..GitProgressMetaDto::default()
            },
            git_achievements: Vec::new(),
            checklist: None,
        });

    let mut git_meta = local.git_meta.clone();
    let effective_github_repo = project
        .github_repo
        .clone()
        .or_else(|| git_meta.github_repo.clone());
    if git_meta.github_repo.is_none() {
        git_meta.github_repo = effective_github_repo.clone();
    }

    let github_snapshot = effective_github_repo
        .as_deref()
        .and_then(|repo| get_cached_github_repo_snapshot(conn, repo).ok().flatten());

    let mut gh_items: Vec<AchievementItemDto> = Vec::new();
    let mut open_prs_count = 0usize;
    let mut open_issues_count = 0usize;
    let mut github_stars: Option<u32> = None;
    let mut ci_conclusion: Option<String> = None;

    if let Some(ref snap) = github_snapshot {
        git_meta.gh_status = "cached".to_string();
        github_stars = Some(snap.repo.stargazers_count);
        if git_meta.latest_tag.is_none() {
            git_meta.latest_tag = snap.releases.first().map(|r| r.tag_name.clone());
        }
        gh_items = snapshot_to_achievements(snap);
        open_prs_count = snap.open_prs_count.max(pr_open_count(&snap.prs));
        let listed_open_issues = snap
            .issues
            .iter()
            .filter(|i| i.state.eq_ignore_ascii_case("open"))
            .count();
        open_issues_count = snap.open_issues_count.max(listed_open_issues);
        ci_conclusion = snap
            .ci_runs
            .first()
            .and_then(|r| r.conclusion.clone().or_else(|| Some(r.status.clone())));
    } else if effective_github_repo.is_some() {
        git_meta.gh_status = "linked".to_string();
    }

    if github_stars.is_none() {
        if let Some(ref repo_slug) = effective_github_repo {
            let key = repo_slug.trim().to_ascii_lowercase();
            if let Some(map) = cached_stars {
                github_stars = map.get(&key).copied();
            } else if let Ok(repos) = list_cached_github_repos(conn) {
                github_stars = repos
                    .into_iter()
                    .find(|r| r.full_name.eq_ignore_ascii_case(&key))
                    .map(|r| r.stargazers_count);
            }
        }
    }

    let merged_pr_ids: HashSet<String> = local
        .git_achievements
        .iter()
        .chain(gh_items.iter())
        .filter(|item| item.kind == AchievementKind::PrMerged)
        .map(|item| item.id.clone())
        .collect();
    git_meta.merged_pr_count = git_meta
        .merged_pr_count
        .max(merged_pr_ids.len())
        .max(github_snapshot.as_ref().map_or(0, |s| s.merged_prs_count));

    let achievements = merge_achievements(&milestones, local.git_achievements, gh_items, handoffs);

    let milestones_total = milestones.len();
    let milestones_done = milestones
        .iter()
        .filter(|m| m.status == MilestoneStatus::Done)
        .count();

    let (source, rule_label, completed, total, percent, stage_label, progress_breakdown) =
        if project.status == ProjectStatus::Completed {
            (
                "status_completed".to_string(),
                "已完成状态锁定规则".to_string(),
                if milestones_total > 0 {
                    Some(milestones_done)
                } else {
                    None
                },
                if milestones_total > 0 {
                    Some(milestones_total)
                } else {
                    None
                },
                Some(100),
                "已完成".to_string(),
                vec![ProgressFactorDto {
                    label: "项目状态".to_string(),
                    weight: 100,
                    earned: 100,
                    detail: "已标记为已完成".to_string(),
                }],
            )
        } else if let Some(raw_pct) = (milestones_done * 100).checked_div(milestones_total) {
            let pct = raw_pct.min(100) as u8;
            let current_stage = milestones
                .iter()
                .find(|m| m.status == MilestoneStatus::InProgress)
                .or_else(|| {
                    milestones
                        .iter()
                        .find(|m| m.status == MilestoneStatus::Todo)
                })
                .map(|m| m.title.clone())
                .unwrap_or_else(|| "全部阶段已完成".to_string());
            (
                "milestones".to_string(),
                "自定义阶段里程碑规则".to_string(),
                Some(milestones_done),
                Some(milestones_total),
                Some(pct),
                current_stage,
                vec![ProgressFactorDto {
                    label: "自定义里程碑".to_string(),
                    weight: 100,
                    earned: pct,
                    detail: format!("{milestones_done}/{milestones_total} 已完成"),
                }],
            )
        } else if let Some(gh_ms_tuple) = github_snapshot.as_ref().and_then(|snap| {
            let tot: u32 = snap
                .milestones
                .iter()
                .map(|m| m.open_issues + m.closed_issues)
                .sum();
            if tot > 0 {
                let closed: u32 = snap.milestones.iter().map(|m| m.closed_issues).sum();
                Some((snap, closed as usize, tot as usize))
            } else {
                None
            }
        }) {
            let (snap, closed, tot) = gh_ms_tuple;
            let pct = ((closed * 100) / tot).min(100) as u8;
            let stage = snap
                .milestones
                .iter()
                .find(|m| m.state == "open")
                .map(|m| m.title.clone())
                .unwrap_or_else(|| "GitHub Milestone".to_string());
            (
                "github_milestones".to_string(),
                "GitHub Milestone 完成率规则".to_string(),
                Some(closed),
                Some(tot),
                Some(pct),
                stage,
                vec![ProgressFactorDto {
                    label: "GitHub Milestones".to_string(),
                    weight: 100,
                    earned: pct,
                    detail: format!("{closed}/{tot} Issue 已关闭"),
                }],
            )
        } else if let Some(ref cl) = local.checklist {
            let pct = ((cl.done * 100) / cl.total).min(100) as u8;
            (
                "checklist".to_string(),
                format!("本地清单规则 ({})", cl.file_name),
                Some(cl.done),
                Some(cl.total),
                Some(pct),
                cl.file_name.clone(),
                vec![ProgressFactorDto {
                    label: cl.file_name.clone(),
                    weight: 100,
                    earned: pct,
                    detail: format!("{}/{} 已勾选", cl.done, cl.total),
                }],
            )
        } else if github_snapshot.is_some() || git_meta.is_git_repo {
            let (src, rule, pct, stage, breakdown) =
                build_composite_progress(project, &git_meta, github_snapshot.as_ref());
            (src, rule, None, None, Some(pct), stage, breakdown)
        } else {
            let label = match project.status {
                ProjectStatus::Completed => "已完成",
                ProjectStatus::InProgress => "进行中",
                ProjectStatus::Incubating => "未开始",
                ProjectStatus::Paused => "已暂停",
                ProjectStatus::Archived => "已归档",
            }
            .to_string();
            let pct = if project.status == ProjectStatus::Incubating {
                Some(0)
            } else {
                None
            };
            (
                "status".to_string(),
                "基础状态兜底".to_string(),
                None,
                None,
                pct,
                label,
                Vec::new(),
            )
        };

    let latest_achievement = achievements.first().cloned();
    let summary = ProjectProgressSummaryDto {
        project_id: project.id.clone(),
        source,
        rule_label,
        completed,
        total,
        percent,
        stage_label,
        milestones_done,
        milestones_total,
        checklist: local.checklist,
        git: git_meta,
        latest_achievement,
        progress_breakdown,
        github_repo: effective_github_repo,
        open_prs_count,
        open_issues_count,
        github_stars,
        ci_conclusion,
    };

    (summary, milestones, achievements, github_snapshot)
}

pub fn get_project_progress(
    conn: &Connection,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    force_refresh: bool,
) -> WpResult<ProjectProgressDetailDto> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let milestones = list_project_milestones_by_id(conn, &project.id)?;
    let handoffs = list_recent_handoffs_for_progress(conn, &project.id, 12)?;
    let (summary, milestones, achievements, github_snapshot) =
        build_project_progress_bundle(conn, &project, milestones, handoffs, force_refresh, None);

    Ok(ProjectProgressDetailDto {
        project: to_summary_ref(&project),
        summary,
        milestones,
        achievements: achievements.into_iter().take(40).collect(),
        github_snapshot,
        generated_at: Utc::now().to_rfc3339(),
    })
}

pub fn get_global_shipped_pulse(
    conn: &Connection,
    stale_threshold_days: u32,
    window_days: Option<u32>,
    limit: Option<usize>,
) -> WpResult<GlobalShippedPulseDto> {
    get_global_shipped_pulse_with_refresh(conn, stale_threshold_days, window_days, limit, false)
}

pub fn get_global_shipped_pulse_with_refresh(
    conn: &Connection,
    stale_threshold_days: u32,
    window_days: Option<u32>,
    limit: Option<usize>,
    force_refresh: bool,
) -> WpResult<GlobalShippedPulseDto> {
    let w = window_days.unwrap_or(14).clamp(1, 90);
    let cap = limit.unwrap_or(18).clamp(1, 60);
    let cutoff_ms = (Utc::now() - Duration::days(w as i64)).timestamp_millis();

    let projects = list_projects(conn, stale_threshold_days, Default::default())?;

    // Batch-load all milestones in one query
    let mut milestones_by_project: HashMap<String, Vec<ProjectMilestoneDto>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, project_id, title, description, status, sort_order, completed_at, created_at, updated_at
             FROM project_milestones
             ORDER BY sort_order ASC, created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], row_to_milestone_dto)?;
        for item in rows {
            let m = item?;
            milestones_by_project
                .entry(m.project_id.clone())
                .or_default()
                .push(m);
        }
    }

    // Batch-load recent handoffs (up to 4 per project)
    let mut handoffs_by_project: HashMap<String, Vec<AchievementItemDto>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, project_id, client_source, summary_lines_json, decision, next_action, created_at
             FROM handoffs
             ORDER BY created_at DESC, id DESC
             LIMIT 150",
        )?;
        let rows = stmt.query_map([], row_to_handoff_dto)?;
        for item in rows {
            let h = item?;
            let list = handoffs_by_project.entry(h.project_id.clone()).or_default();
            if list.len() >= 4 {
                continue;
            }
            let summary = h
                .summary_lines
                .first()
                .map(String::as_str)
                .unwrap_or("")
                .trim();
            if summary.is_empty() {
                continue;
            }
            list.push(AchievementItemDto {
                id: format!("handoff:{}", h.id),
                kind: AchievementKind::Handoff,
                title: summary.chars().take(120).collect(),
                badge: Some(client_short_label(h.client_source).to_string()),
                scope: None,
                url: None,
                additions: None,
                deletions: None,
                timestamp: h.created_at,
                source: "handoff".to_string(),
            });
        }
    }

    let cached_stars_by_repo: HashMap<String, u32> = list_cached_github_repos(conn)
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.full_name.trim().to_ascii_lowercase(), r.stargazers_count))
        .collect();

    let mut project_summaries: HashMap<String, ProjectProgressSummaryDto> =
        HashMap::with_capacity(projects.len());
    let mut open_prs: Vec<GlobalAchievementItemDto> = Vec::new();
    let mut all_achievements: Vec<GlobalAchievementItemDto> = Vec::new();
    let mut stats = ShippedPulseStatsDto::default();

    for project in &projects {
        if project.status == ProjectStatus::Archived {
            continue;
        }
        let ms = milestones_by_project
            .remove(&project.id)
            .unwrap_or_default();
        let hs = handoffs_by_project.remove(&project.id).unwrap_or_default();
        let (summary, _, achievements, _) = build_project_progress_bundle(
            conn,
            project,
            ms,
            hs,
            force_refresh,
            Some(&cached_stars_by_repo),
        );
        stats.open_prs_count += summary.open_prs_count;
        stats.open_issues_count += summary.open_issues_count;
        if summary.percent.is_some()
            || summary.git.merged_pr_count > 0
            || summary.open_prs_count > 0
            || summary.git.latest_tag.is_some()
        {
            stats.tracked_with_progress += 1;
        }
        project_summaries.insert(project.id.clone(), summary);

        for item in achievements {
            let ts_ms = parse_rfc3339_sort_key(&item.timestamp);
            if ts_ms >= cutoff_ms {
                match item.kind {
                    AchievementKind::PrOpen => {}
                    AchievementKind::PrMerged => stats.merged_prs_14d += 1,
                    AchievementKind::Release => stats.releases_14d += 1,
                    AchievementKind::MilestoneDone => stats.milestones_done_14d += 1,
                    AchievementKind::FeatureCommit => stats.feature_commits_14d += 1,
                    AchievementKind::Handoff => {}
                }
            }
            let is_open_pr = item.kind == AchievementKind::PrOpen;
            // Surface meaningful shipped deliverables globally (all open/merged PRs, milestones,
            // releases, feature commits, plus recent handoffs when within the window)
            let include_in_recent = item.kind != AchievementKind::Handoff || ts_ms >= cutoff_ms;
            if is_open_pr || include_in_recent {
                let global_item = GlobalAchievementItemDto {
                    project_id: project.id.clone(),
                    project_name: project.name.clone(),
                    project_slug: project.slug.clone(),
                    project_status: project.status,
                    item,
                };
                if is_open_pr {
                    open_prs.push(global_item.clone());
                }
                if include_in_recent {
                    all_achievements.push(global_item);
                }
            }
        }
    }

    open_prs.sort_by(|a, b| {
        parse_rfc3339_sort_key(&b.item.timestamp)
            .cmp(&parse_rfc3339_sort_key(&a.item.timestamp))
            .then_with(|| a.project_name.cmp(&b.project_name))
            .then_with(|| a.item.id.cmp(&b.item.id))
    });

    all_achievements.sort_by(|a, b| {
        parse_rfc3339_sort_key(&b.item.timestamp)
            .cmp(&parse_rfc3339_sort_key(&a.item.timestamp))
            .then_with(|| a.project_name.cmp(&b.project_name))
            .then_with(|| a.item.id.cmp(&b.item.id))
    });
    all_achievements.truncate(cap);

    Ok(GlobalShippedPulseDto {
        window_days: w,
        stats,
        open_prs,
        recent_achievements: all_achievements,
        project_summaries,
        generated_at: Utc::now().to_rfc3339(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use crate::dto::projects::CreateProjectRequest;
    use crate::projects::create_project;
    use tempfile::TempDir;

    fn run_git_test(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git must execute in tests");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn parse_github_remotes_and_pr_commits() {
        assert_eq!(
            parse_github_owner_repo("https://github.com/octocat/Hello-World.git"),
            Some("octocat/Hello-World".to_string())
        );
        assert_eq!(
            parse_github_owner_repo("git@github.com:my_org/my-repo.git"),
            Some("my_org/my-repo".to_string())
        );
        assert_eq!(
            parse_github_owner_repo("https://gitlab.com/org/repo.git"),
            None
        );

        assert_eq!(
            parse_merge_pr_subject_and_body(
                "Merge pull request #42 from user/feat-zip",
                "\nExport sessions cleanly\n\nMore notes"
            ),
            Some((42, "Export sessions cleanly".to_string()))
        );
        assert_eq!(
            parse_merge_pr_subject_and_body("feat(ui): polish drawer spacing (#108)", ""),
            Some((108, "feat(ui): polish drawer spacing".to_string()))
        );

        let cc = parse_conventional_commit("feat(usage): add quota bar").unwrap();
        assert_eq!(cc.kind_key, "feat");
        assert_eq!(cc.scope.as_deref(), Some("usage"));
        assert_eq!(cc.title, "add quota bar");
        assert!(cc.is_highlight);
    }

    #[test]
    fn milestones_checklist_and_local_git_pr_timeline_work_end_to_end() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let repo_dir = tmp.path().join("demo-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();

        // Initialize a real local git repository with conventional commit, squash PR commit, tag, and TODO.md
        run_git_test(&repo_dir, &["init"]);
        run_git_test(&repo_dir, &["config", "user.name", "Test User"]);
        run_git_test(&repo_dir, &["config", "user.email", "test@example.com"]);
        run_git_test(
            &repo_dir,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/example-org/demo-repo.git",
            ],
        );

        std::fs::write(
            repo_dir.join("TODO.md"),
            "# Tasks\n- [x] Init repository\n- [x] Build parser\n- [ ] Write docs\n",
        )
        .unwrap();
        run_git_test(&repo_dir, &["add", "."]);
        run_git_test(
            &repo_dir,
            &["commit", "-m", "feat(core): initial progress parser"],
        );

        std::fs::write(repo_dir.join("CHANGELOG.tmp"), "ready").unwrap();
        run_git_test(&repo_dir, &["add", "."]);
        run_git_test(
            &repo_dir,
            &["commit", "-m", "Support batch zip download (#17)"],
        );
        run_git_test(&repo_dir, &["tag", "-a", "v0.2.0", "-m", "Beta 2 Release"]);

        let db_path = data_root.join("hub.db");
        let conn = open_connection(&db_path).unwrap();
        let proj = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "Demo Repo".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: Some(repo_dir.to_string_lossy().into_owned()),
                quick_commands: vec![],
            },
        )
        .unwrap();

        // Before adding milestones, checklist progress + git PR/tag metadata must populate automatically
        let detail_before = get_project_progress(&conn, 7, &proj.id, true).unwrap();
        assert_eq!(detail_before.summary.source, "checklist");
        assert_eq!(detail_before.summary.completed, Some(2));
        assert_eq!(detail_before.summary.total, Some(3));
        assert_eq!(detail_before.summary.percent, Some(66));
        assert_eq!(
            detail_before.summary.git.latest_tag.as_deref(),
            Some("v0.2.0")
        );
        assert_eq!(detail_before.summary.git.merged_pr_count, 1);
        assert!(detail_before
            .achievements
            .iter()
            .any(|a| a.kind == AchievementKind::PrMerged && a.badge.as_deref() == Some("#17")));
        assert!(detail_before
            .achievements
            .iter()
            .any(|a| a.kind == AchievementKind::Release && a.badge.as_deref() == Some("v0.2.0")));
        assert!(detail_before
            .achievements
            .iter()
            .any(|a| a.kind == AchievementKind::FeatureCommit));

        // Apply engineering template & complete 2 stages -> progress source upgrades cleanly to milestones (40%)
        let ms = apply_milestone_template(
            &conn,
            7,
            &proj.id,
            ApplyMilestoneTemplateRequest {
                template: "engineering".to_string(),
            },
        )
        .unwrap();
        assert_eq!(ms.len(), 5);

        for item in ms.iter().take(2) {
            update_project_milestone(
                &conn,
                &item.id,
                UpdateMilestoneRequest {
                    status: Some(MilestoneStatus::Done),
                    ..Default::default()
                },
            )
            .unwrap();
        }

        let detail_after = get_project_progress(&conn, 7, &proj.id, false).unwrap();
        assert_eq!(detail_after.summary.source, "milestones");
        assert_eq!(detail_after.summary.milestones_done, 2);
        assert_eq!(detail_after.summary.milestones_total, 5);
        assert_eq!(detail_after.summary.percent, Some(40));

        let global = get_global_shipped_pulse(&conn, 7, Some(14), Some(10)).unwrap();
        assert!(global.stats.merged_prs_14d >= 1);
        assert!(global.stats.releases_14d >= 1);
        assert!(global.stats.milestones_done_14d >= 2);
        assert!(global.project_summaries.contains_key(&proj.id));
    }

    #[test]
    fn transparent_composite_rule_computes_weighted_github_progress() {
        use crate::dto::github::{
            GitHubCiRunDto, GitHubPrSummaryDto, GitHubReleaseDto, GitHubRepoItemDto,
        };
        use crate::github::save_github_repo_snapshot;

        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let proj = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "Cloud Repo".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();
        crate::projects::update_project(
            &conn,
            &data_root,
            7,
            &proj.id,
            crate::dto::projects::UpdateProjectRequest {
                github_repo: Some(Some("alice/cloud-repo".to_string())),
                ..Default::default()
            },
        )
        .unwrap();

        save_github_repo_snapshot(
            &conn,
            &GitHubRepoSnapshotDto {
                repo: GitHubRepoItemDto {
                    full_name: "alice/cloud-repo".to_string(),
                    name: "cloud-repo".to_string(),
                    owner: "alice".to_string(),
                    html_url: "https://github.com/alice/cloud-repo".to_string(),
                    description: None,
                    default_branch: "main".to_string(),
                    private: false,
                    stargazers_count: 5,
                    forks_count: 1,
                    open_issues_count: 2,
                    language: Some("TypeScript".to_string()),
                    pushed_at: Some(Utc::now().to_rfc3339()),
                },
                branches_count: 3,
                prs: vec![
                    GitHubPrSummaryDto {
                        number: 1,
                        title: "Initial PR".to_string(),
                        state: "closed".to_string(),
                        draft: false,
                        merged: true,
                        merged_at: Some(Utc::now().to_rfc3339()),
                        html_url: "https://github.com/alice/cloud-repo/pull/1".to_string(),
                        user_login: Some("alice".to_string()),
                        head_ref: Some("feat/init".to_string()),
                        base_ref: Some("main".to_string()),
                        labels: vec![],
                        created_at: Utc::now().to_rfc3339(),
                        updated_at: Utc::now().to_rfc3339(),
                    },
                    GitHubPrSummaryDto {
                        number: 2,
                        title: "WIP feature".to_string(),
                        state: "open".to_string(),
                        draft: false,
                        merged: false,
                        merged_at: None,
                        html_url: "https://github.com/alice/cloud-repo/pull/2".to_string(),
                        user_login: Some("alice".to_string()),
                        head_ref: Some("feat/next".to_string()),
                        base_ref: Some("main".to_string()),
                        labels: vec![],
                        created_at: Utc::now().to_rfc3339(),
                        updated_at: Utc::now().to_rfc3339(),
                    },
                ],
                open_prs_count: 1,
                merged_prs_count: 1,
                issues: vec![],
                open_issues_count: 2,
                closed_issues_count: 2,
                milestones: vec![],
                ci_runs: vec![GitHubCiRunDto {
                    id: 100,
                    name: "CI".to_string(),
                    status: "completed".to_string(),
                    conclusion: Some("success".to_string()),
                    head_branch: Some("main".to_string()),
                    head_sha: Some("deadbeef1234".to_string()),
                    html_url: "https://github.com/alice/cloud-repo/actions/runs/100".to_string(),
                    created_at: Utc::now().to_rfc3339(),
                }],
                releases: vec![GitHubReleaseDto {
                    tag_name: "v0.1.0".to_string(),
                    name: Some("Alpha".to_string()),
                    html_url: "https://github.com/alice/cloud-repo/releases/tag/v0.1.0".to_string(),
                    published_at: Some(Utc::now().to_rfc3339()),
                    prerelease: true,
                }],
                fetched_at: Utc::now().to_rfc3339(),
            },
        )
        .unwrap();

        let detail = get_project_progress(&conn, 7, &proj.id, false).unwrap();
        assert_eq!(detail.summary.source, "github_composite");
        // Issue: 2/4 = 0.5*35 = 18; PR: 1/2 = 0.5*35 = 18; Release = 15; CI success = 15 -> 66%
        assert_eq!(detail.summary.percent, Some(66));
        assert_eq!(detail.summary.progress_breakdown.len(), 4);
        assert_eq!(detail.summary.open_prs_count, 1);
        assert_eq!(detail.summary.open_issues_count, 2);
        assert_eq!(detail.summary.ci_conclusion.as_deref(), Some("success"));
    }

    #[test]
    fn global_shipped_pulse_surfaces_open_prs_draft_scope_and_refresh() {
        use crate::dto::github::{GitHubPrSummaryDto, GitHubRepoItemDto};
        use crate::github::save_github_repo_snapshot;

        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let active = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "Pulse Demo".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();
        crate::projects::update_project(
            &conn,
            &data_root,
            7,
            &active.id,
            crate::dto::projects::UpdateProjectRequest {
                github_repo: Some(Some("bob/pulse-demo".to_string())),
                ..Default::default()
            },
        )
        .unwrap();

        let archived = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "Archived Demo".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::Archived),
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();
        crate::projects::update_project(
            &conn,
            &data_root,
            7,
            &archived.id,
            crate::dto::projects::UpdateProjectRequest {
                github_repo: Some(Some("bob/archived-demo".to_string())),
                ..Default::default()
            },
        )
        .unwrap();

        let now = Utc::now();
        let t_merged = (now - Duration::hours(5)).to_rfc3339();
        let t_open_ready = (now - Duration::hours(2)).to_rfc3339();
        let t_open_draft = (now - Duration::hours(1)).to_rfc3339();

        save_github_repo_snapshot(
            &conn,
            &GitHubRepoSnapshotDto {
                repo: GitHubRepoItemDto {
                    full_name: "bob/pulse-demo".to_string(),
                    name: "pulse-demo".to_string(),
                    owner: "bob".to_string(),
                    html_url: "https://github.com/bob/pulse-demo".to_string(),
                    description: None,
                    default_branch: "main".to_string(),
                    private: false,
                    stargazers_count: 1,
                    forks_count: 0,
                    open_issues_count: 0,
                    language: Some("Rust".to_string()),
                    pushed_at: Some(t_open_draft.clone()),
                },
                branches_count: 3,
                prs: vec![
                    GitHubPrSummaryDto {
                        number: 10,
                        title: "Merged foundation".to_string(),
                        state: "closed".to_string(),
                        draft: false,
                        merged: true,
                        merged_at: Some(t_merged.clone()),
                        html_url: "https://github.com/bob/pulse-demo/pull/10".to_string(),
                        user_login: Some("bob".to_string()),
                        head_ref: Some("feat/base".to_string()),
                        base_ref: Some("main".to_string()),
                        labels: vec![],
                        created_at: t_merged.clone(),
                        updated_at: t_merged,
                    },
                    GitHubPrSummaryDto {
                        number: 11,
                        title: "Ready open PR".to_string(),
                        state: "open".to_string(),
                        draft: false,
                        merged: false,
                        merged_at: None,
                        html_url: "https://github.com/bob/pulse-demo/pull/11".to_string(),
                        user_login: Some("bob".to_string()),
                        head_ref: Some("feat/open-pr".to_string()),
                        base_ref: Some("main".to_string()),
                        labels: vec![],
                        created_at: t_open_ready.clone(),
                        updated_at: t_open_ready,
                    },
                    GitHubPrSummaryDto {
                        number: 12,
                        title: "Draft open PR".to_string(),
                        state: "open".to_string(),
                        draft: true,
                        merged: false,
                        merged_at: None,
                        html_url: "https://github.com/bob/pulse-demo/pull/12".to_string(),
                        user_login: Some("bob".to_string()),
                        head_ref: Some("wip/draft".to_string()),
                        base_ref: Some("main".to_string()),
                        labels: vec![],
                        created_at: t_open_draft.clone(),
                        updated_at: t_open_draft.clone(),
                    },
                ],
                open_prs_count: 2,
                merged_prs_count: 1,
                issues: vec![],
                open_issues_count: 0,
                closed_issues_count: 0,
                milestones: vec![],
                ci_runs: vec![],
                releases: vec![],
                fetched_at: t_open_draft.clone(),
            },
        )
        .unwrap();

        save_github_repo_snapshot(
            &conn,
            &GitHubRepoSnapshotDto {
                repo: GitHubRepoItemDto {
                    full_name: "bob/archived-demo".to_string(),
                    name: "archived-demo".to_string(),
                    owner: "bob".to_string(),
                    html_url: "https://github.com/bob/archived-demo".to_string(),
                    description: None,
                    default_branch: "main".to_string(),
                    private: false,
                    stargazers_count: 0,
                    forks_count: 0,
                    open_issues_count: 0,
                    language: None,
                    pushed_at: Some(t_open_draft.clone()),
                },
                branches_count: 1,
                prs: vec![GitHubPrSummaryDto {
                    number: 99,
                    title: "Archived open PR".to_string(),
                    state: "open".to_string(),
                    draft: false,
                    merged: false,
                    merged_at: None,
                    html_url: "https://github.com/bob/archived-demo/pull/99".to_string(),
                    user_login: Some("bob".to_string()),
                    head_ref: Some("old/pr".to_string()),
                    base_ref: Some("main".to_string()),
                    labels: vec![],
                    created_at: t_open_draft.clone(),
                    updated_at: t_open_draft.clone(),
                }],
                open_prs_count: 1,
                merged_prs_count: 0,
                issues: vec![],
                open_issues_count: 0,
                closed_issues_count: 0,
                milestones: vec![],
                ci_runs: vec![],
                releases: vec![],
                fetched_at: t_open_draft,
            },
        )
        .unwrap();

        assert_eq!(
            serde_json::to_value(AchievementKind::PrOpen).unwrap(),
            serde_json::json!("pr_open")
        );

        let pulse =
            get_global_shipped_pulse_with_refresh(&conn, 7, Some(14), Some(20), true).unwrap();
        assert_eq!(pulse.stats.open_prs_count, 2);
        assert_eq!(pulse.stats.merged_prs_14d, 1);
        assert_eq!(pulse.open_prs.len(), 2);

        // Sorted by timestamp descending: #12 (draft, 1h ago) before #11 (ready, 2h ago)
        let draft_pr = &pulse.open_prs[0].item;
        assert_eq!(draft_pr.id, "pr_open:12");
        assert_eq!(draft_pr.kind, AchievementKind::PrOpen);
        assert_eq!(draft_pr.badge.as_deref(), Some("#12"));
        assert_eq!(draft_pr.scope.as_deref(), Some("draft"));
        assert_eq!(draft_pr.source, "github_api");
        assert_eq!(
            draft_pr.url.as_deref(),
            Some("https://github.com/bob/pulse-demo/pull/12")
        );

        let ready_pr = &pulse.open_prs[1].item;
        assert_eq!(ready_pr.id, "pr_open:11");
        assert_eq!(ready_pr.kind, AchievementKind::PrOpen);
        assert_eq!(ready_pr.scope.as_deref(), Some("feat/open-pr"));

        // Open PRs are also surfaced in recent_achievements alongside merged PRs
        assert!(pulse
            .recent_achievements
            .iter()
            .any(|a| a.item.id == "pr_open:12" && a.item.kind == AchievementKind::PrOpen));
        assert!(pulse
            .recent_achievements
            .iter()
            .any(|a| a.item.id == "pr_open:11" && a.item.kind == AchievementKind::PrOpen));
        assert!(pulse
            .recent_achievements
            .iter()
            .any(|a| a.item.id == "pr:10" && a.item.kind == AchievementKind::PrMerged));
        assert!(!pulse.open_prs.iter().any(|a| a.item.id == "pr_open:99"));
    }
}
