use std::collections::HashMap;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::ResolvedClientRoots;
use crate::dto::common::{ClientSource, ProjectStatus};
use crate::dto::intelligence::{
    AdvisorContextBundleDto, AdvisorConversationDto, AdvisorMessageDto, AdvisorReportDto,
    AppendAdvisorMessageRequest, BuildAdvisorContextRequest, CreateAdvisorConversationRequest,
    CreateAdvisorReportRequest, EvidenceCapsuleDto, GitWorktreeItemDto, PatchAdvisorReportRequest,
    PortfolioBriefDto, PreShipCheckItemDto, ProjectAdvisorBriefDto, ProjectHygieneItemDto,
    ProjectModelUsageItemDto, ProjectStoryEventDto, StalledDecisionCardDto, WipHealthDto,
};
use crate::dto::mcp::{GetWorkflowBriefInput, GetWorkflowBriefOutput};
use crate::dto::progress::MilestoneStatus;
use crate::dto::projects::{ListProjectsQuery, ProjectDto};
use crate::error::{WpError, WpResult};
use crate::git::{inspect_status, run_git_bytes};
use crate::github::get_cached_github_repo_snapshot;
use crate::habits::{
    compute_workflow_habits, list_experience_cards, load_session_intel_rows,
    match_workspace_to_project,
};
use crate::handoffs::list_recent_handoffs;
use crate::ideas::list_ideas;
use crate::instruction_audit::audit_instructions;
use crate::progress::list_project_milestones_by_id;
use crate::projects::{list_projects, normalize_path_key, resolve_project};
use crate::skill_intel::compute_skill_audit_overview;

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
    all_projects: &[ProjectDto],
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
        let matched = match_workspace_to_project(s.workspace_path.as_deref(), all_projects);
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
    let all_projects = list_projects(conn, stale_days, ListProjectsQuery::default())?;
    let sessions = load_session_intel_rows(conn)?;
    build_project_brief_inner(conn, &proj, &sessions, &all_projects)
}

pub fn build_portfolio_brief(
    conn: &Connection,
    _data_root: &Path,
    _roots: &ResolvedClientRoots,
    stale_days: u32,
) -> WpResult<PortfolioBriefDto> {
    let projects = list_projects(conn, stale_days, ListProjectsQuery::default())?;
    let sessions = load_session_intel_rows(conn)?;

    let mut summaries = Vec::with_capacity(projects.len());
    let mut stalled_decisions = Vec::new();
    let mut hygiene_alerts = Vec::new();
    let mut silent_progress_projects = Vec::new();

    for proj in &projects {
        if proj.status == ProjectStatus::Archived {
            continue;
        }
        let brief = build_project_brief_inner(conn, proj, &sessions, &projects)?;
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
            last_handoff_at: None,
            last_session_at: brief.storyline.first().map(|s| s.timestamp.clone()),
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
    let budget_mode = match req.budget_mode.as_deref() {
        Some("standard") => "standard".to_string(),
        _ => "compact".to_string(),
    };
    let max_chars = if budget_mode == "standard" {
        24_000
    } else {
        8_000
    };

    let mut capsules = Vec::new();
    let mut sections = Vec::new();

    match scenario.as_str() {
        "project_brief" if req.target_id.is_some() => {
            let tid = req.target_id.as_deref().unwrap_or("");
            let brief = build_project_advisor_brief(conn, data_root, roots, stale_days, tid)?;
            sections.push(format!(
                "### Project Brief: {}\n{}",
                brief.project_name, brief.task_context_pack
            ));
            capsules.push(EvidenceCapsuleDto {
                kind: "git".to_string(),
                label: format!(
                    "Git: {} ({} dirty)",
                    brief.git_branch.as_deref().unwrap_or("none"),
                    brief.git_changed_files
                ),
                detail: format!(
                    "Unpushed: {}, Worktrees: {}",
                    brief.unpushed_commits,
                    brief.worktrees.len()
                ),
            });
            if let Some(ref dm) = brief.dominant_model {
                capsules.push(EvidenceCapsuleDto {
                    kind: "model".to_string(),
                    label: format!("Primary Model: {dm}"),
                    detail: format!(
                        "Client: {}",
                        brief.dominant_client.map(|c| c.as_str()).unwrap_or("auto")
                    ),
                });
            }
        }
        "skill_audit" => {
            let audit = compute_skill_audit_overview(conn, data_root, roots)?;
            sections.push(format!(
                "### Skill Audit\nTotal: {} | Core: {} | Unused: {} | Drift: {} | Desc tokens: {}",
                audit.total_skills,
                audit.core_skills,
                audit.unused_skills,
                audit.drift_count,
                audit.total_description_tokens
            ));
            for sk in audit.skills.iter().take(12) {
                sections.push(format!(
                    "- `{}` [{}] score={} 30d={} trend={} warnings={}",
                    sk.slug,
                    sk.grade,
                    sk.composite_score,
                    sk.usage.mentions_30d,
                    sk.usage.trend,
                    sk.lint.warnings.join("; ")
                ));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "skills".to_string(),
                label: format!(
                    "Skills: {} audited ({} drift)",
                    audit.total_skills, audit.drift_count
                ),
                detail: format!("Overlap pairs: {}", audit.overlap_pairs.len()),
            });
        }
        "instructions_audit" => {
            let ins = audit_instructions(conn, data_root, roots)?;
            sections.push(format!(
                "### Instructions Audit (Read-Only)\nOverall score: {}/100",
                ins.overall_score
            ));
            for c in &ins.clients {
                sections.push(format!(
                    "- {} ({}): {} bytes, ~{} tokens, score={}",
                    c.label,
                    c.client.as_str(),
                    c.byte_count,
                    c.estimated_tokens,
                    c.score
                ));
            }
            if !ins.findings.is_empty() {
                sections.push("Findings:".to_string());
                for f in ins.findings.iter().take(10) {
                    sections.push(format!("- [{}] {}: {}", f.severity, f.title, f.detail));
                }
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "instructions".to_string(),
                label: format!("Instruction Score: {}/100", ins.overall_score),
                detail: format!(
                    "{} finding(s), {} drift rule(s)",
                    ins.findings.len(),
                    ins.drift_rows.len()
                ),
            });
        }
        "habits" => {
            let habits = compute_workflow_habits(conn, data_root, roots, stale_days, 30)?;
            sections.push(format!(
                "### Workflow Habits (30d)\nHealth: {}/100 | Sessions: {} | Dominant: {} + {}",
                habits.health_score.overall,
                habits.total_sessions_analyzed,
                habits.dominant_client.map(|c| c.as_str()).unwrap_or("none"),
                habits.dominant_model.as_deref().unwrap_or("none")
            ));
            for row in habits.project_model_matrix.iter().take(8) {
                sections.push(format!(
                    "- {} -> {} ({} sessions)",
                    row.project_name,
                    row.dominant_model.as_deref().unwrap_or("n/a"),
                    row.total_sessions
                ));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "habits".to_string(),
                label: format!(
                    "Health {}/100 · {} sessions",
                    habits.health_score.overall, habits.total_sessions_analyzed
                ),
                detail: format!("Late night: {:.1}%", habits.late_night_share_pct),
            });
        }
        _ => {
            let portfolio = build_portfolio_brief(conn, data_root, roots, stale_days)?;
            let habits = compute_workflow_habits(conn, data_root, roots, stale_days, 30)?;
            sections.push(format!(
                "### Global Portfolio\nHealth: {}/100 | WIP: {}/{} ({}) | Stalled: {}",
                habits.health_score.overall,
                portfolio.wip_health.in_progress_count,
                portfolio.wip_health.recommended_wip_limit,
                portfolio.wip_health.overload_level,
                portfolio.wip_health.stalled_count
            ));
            for item in &portfolio.daily_focus_items {
                sections.push(format!("- Focus: {item}"));
            }
            capsules.push(EvidenceCapsuleDto {
                kind: "portfolio".to_string(),
                label: format!(
                    "WIP {}/{} · Health {}/100",
                    portfolio.wip_health.in_progress_count,
                    portfolio.wip_health.recommended_wip_limit,
                    habits.health_score.overall
                ),
                detail: portfolio.daily_focus_items.join(" | "),
            });
        }
    }

    if let Some(ref extra) = req.extra_query {
        let trimmed = extra.trim();
        if !trimmed.is_empty() {
            sections.push(format!("### User Focus\n{trimmed}"));
        }
    }

    let mut context_markdown = sections.join("\n\n");
    if context_markdown.len() > max_chars {
        let mut cut = max_chars;
        while cut > 0 && !context_markdown.is_char_boundary(cut) {
            cut -= 1;
        }
        context_markdown.truncate(cut);
    }

    let mut hasher = Sha256::new();
    hasher.update(scenario.as_bytes());
    hasher.update(req.target_id.as_deref().unwrap_or("").as_bytes());
    hasher.update(context_markdown.as_bytes());
    let prompt_fingerprint = hex::encode(hasher.finalize());

    let cached_report = find_report_by_fingerprint(conn, &scenario, &prompt_fingerprint)?;
    let estimated_input_tokens = (context_markdown.len() as u64).div_ceil(4);

    let system_prompt = "You are a strictly READ-ONLY personal engineering workflow advisor. \
        Analyze the supplied metrics, evidence, and project state concisely. \
        Never claim to write or modify local files on disk; if proposing edits to instructions or skills, provide clean copyable markdown drafts or unified diffs."
        .to_string();

    Ok(AdvisorContextBundleDto {
        scenario,
        target_id: req.target_id,
        budget_mode,
        prompt_fingerprint,
        estimated_input_tokens,
        system_prompt,
        context_markdown,
        evidence_capsules: capsules,
        cached_report,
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
    let habits = compute_workflow_habits(conn, data_root, roots, stale_days, 30)?;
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
                project_slug = Some(brief.project_slug);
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
    next_steps.truncate(4);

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
            .map(|c| format!("{}: {}", c.title, c.summary))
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
            .map(|s| format!("{} [{}] (30d: {})", s.slug, s.grade, s.usage.mentions_30d))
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
                .find(|l| !l.trim().is_empty())
                .unwrap_or(&r.title);
            line.chars().take(240).collect()
        });

    let wip_summary = format!(
        "{}/{} active ({}) · {} stalled",
        portfolio.wip_health.in_progress_count,
        portfolio.wip_health.recommended_wip_limit,
        portfolio.wip_health.overload_level,
        portfolio.wip_health.stalled_count
    );

    Ok(GetWorkflowBriefOutput {
        health_score: habits.health_score.overall,
        dominant_client: dom_client,
        dominant_model: dom_model,
        wip_summary,
        project_slug,
        next_steps,
        pinned_experiences,
        skill_hints,
        latest_advisor_summary,
        generated_at: Utc::now().to_rfc3339(),
    })
}
