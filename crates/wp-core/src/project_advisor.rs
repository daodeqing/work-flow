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
use crate::git::{inspect_status, run_git_bytes};
use crate::github::get_cached_github_repo_snapshot;
use crate::habits::{
    compute_workflow_habits_readonly, list_experience_cards, list_work_modes,
    load_session_intel_rows, ProjectPathMatcher,
};
use crate::handoffs::list_recent_handoffs;
use crate::ideas::list_ideas;
use crate::instruction_audit::audit_instructions;
use crate::progress::list_project_milestones_by_id;
use crate::projects::{list_projects_raw, normalize_path_key, resolve_project};
use crate::retro::generate_weekly_retro;
use crate::sessions::truncate_chars;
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

    match (scenario.as_str(), normalized_target_id.as_deref()) {
        ("project_brief", Some(tid)) => {
            let brief = build_project_advisor_brief(conn, data_root, roots, stale_days, tid)?;
            let passed_checks = brief.pre_ship_checks.iter().filter(|c| c.passed).count();
            let total_checks = brief.pre_ship_checks.len();

            sections.push(format!(
                "### Project Brief: {} (`{}`)\nStatus: {} · Stage: {} ({}%) · Stale: {}d · Linked ideas: {}\n{}",
                brief.project_name,
                brief.project_slug,
                brief.status.as_str(),
                brief.stage_label,
                brief.completion_pct,
                brief.stale_days,
                brief.linked_ideas_count,
                brief.task_context_pack
            ));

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
                for ms in brief.pending_milestones.iter().take(6) {
                    lines.push(format!("- {ms}"));
                }
                sections.push(lines.join("\n"));
            }

            if let Some(ref hs) = brief.latest_handoff_summary {
                if !hs.trim().is_empty() {
                    sections.push(format!(
                        "### Latest Handoff\n{}",
                        truncate_chars(hs.trim(), 320)
                    ));
                }
            }

            if !brief.storyline.is_empty() {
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

            capsules.push(EvidenceCapsuleDto {
                kind: "git".to_string(),
                label: format!(
                    "Git: {} ({} dirty)",
                    brief.git_branch.as_deref().unwrap_or("none"),
                    brief.git_changed_files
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
                for sk in audit.skills.iter().take(12) {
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
                for pair in audit.overlap_pairs.iter().take(6) {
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
                for f in ins.findings.iter().take(10) {
                    flines.push(format!("- [{}] {}: {}", f.severity, f.title, f.detail));
                }
                sections.push(flines.join("\n"));
            }
            if !ins.mcp_parity.is_empty() {
                let mut mlines = vec!["### MCP Server Parity".to_string()];
                for m in ins.mcp_parity.iter().take(8) {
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

            if !habits.project_model_matrix.is_empty() {
                let mut mlines = vec!["### Project x Model Matrix".to_string()];
                for row in habits.project_model_matrix.iter().take(8) {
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
            if !habits.experiences.is_empty() {
                let mut elines = vec!["### Active Experience Cards".to_string()];
                for ex in habits.experiences.iter().take(4) {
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
                for pat in report.patterns.iter().take(6) {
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
                sections.push(format!(
                    "### Error Triage (Sanitized)\nKeywords: {}\nLocal matches: {}\n```\n{}\n```",
                    if tri.query_terms.is_empty() {
                        "none".to_string()
                    } else {
                        tri.query_terms.join(", ")
                    },
                    tri.local_matches.len(),
                    truncate_chars(&tri.sanitized_error_text, 1200)
                ));
                if !tri.local_matches.is_empty() {
                    let mut ml = vec!["### Matched Local History".to_string()];
                    for m in tri.local_matches.iter().take(5) {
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
            let portfolio = build_portfolio_brief(conn, data_root, roots, stale_days)?;
            let habits = compute_workflow_habits_readonly(conn, data_root, roots, stale_days, 30)?;
            let experiences = list_experience_cards(conn, false)?;
            let ins = audit_instructions(conn, data_root, roots)?;
            let inbox_ideas = list_ideas(
                conn,
                crate::dto::ideas::ListIdeasQuery {
                    status: Some(crate::dto::common::IdeaStatus::Inbox),
                    limit: Some(50),
                    ..Default::default()
                },
            )?;

            sections.push(format!(
                "### Global Portfolio\nHealth: {}/100 | Projects: {} total ({} in-progress / WIP cap {}, {} completed, {} stalled)\nOverload: {} | Recent sessions (30d): {} | Inbox ideas: {}",
                habits.health_score.overall,
                portfolio.wip_health.total_projects,
                portfolio.wip_health.in_progress_count,
                portfolio.wip_health.recommended_wip_limit,
                portfolio.wip_health.completed_count,
                portfolio.wip_health.stalled_count,
                portfolio.wip_health.overload_level,
                habits.total_sessions_analyzed,
                inbox_ideas.len()
            ));

            let mut focus_lines = vec!["### Daily Focus".to_string()];
            for item in &portfolio.daily_focus_items {
                focus_lines.push(format!("- {item}"));
            }
            sections.push(focus_lines.join("\n"));

            let mut pillar_lines = vec!["### Health Pillars".to_string()];
            for p in &habits.health_score.pillars {
                pillar_lines.push(format!("- **{}**: {}/100 ({})", p.label, p.score, p.detail));
            }
            sections.push(pillar_lines.join("\n"));

            if !portfolio.project_summaries.is_empty() {
                let mut proj_lines = vec!["### Active Projects".to_string()];
                for p in portfolio.project_summaries.iter().take(6) {
                    let git_note = if p.git_dirty {
                        format!("dirty({})", p.git_changed_files)
                    } else if p.unpushed_commits > 0 {
                        format!("unpushed({})", p.unpushed_commits)
                    } else {
                        "clean".to_string()
                    };
                    proj_lines.push(format!(
                        "- **{}** (`{}`): {} · {}% ({}) · git: {} · next: {}",
                        p.project_name,
                        p.project_slug,
                        p.status.as_str(),
                        p.completion_pct,
                        p.stage_label,
                        git_note,
                        p.deterministic_next_steps
                            .first()
                            .map(|s| truncate_chars(s, 100))
                            .unwrap_or_else(|| "Review next milestone".to_string())
                    ));
                }
                sections.push(proj_lines.join("\n"));
            }

            if !portfolio.hygiene_alerts.is_empty() {
                let mut hlines = vec!["### Git Hygiene Alerts".to_string()];
                for h in portfolio.hygiene_alerts.iter().take(5) {
                    hlines.push(format!(
                        "- {}: {} changed, {} unpushed, {} worktree(s)",
                        h.project_name, h.changed_files, h.unpushed_commits, h.worktree_count
                    ));
                }
                sections.push(hlines.join("\n"));
            }

            if !experiences.is_empty() {
                let mut elines = vec!["### Pinned & Recent Experiences".to_string()];
                for ex in experiences.iter().take(4) {
                    elines.push(format!(
                        "- {}: {}",
                        ex.title,
                        truncate_chars(&ex.summary, 140)
                    ));
                }
                sections.push(elines.join("\n"));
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
            capsules.push(EvidenceCapsuleDto {
                kind: "hygiene".to_string(),
                label: format!(
                    "Hygiene: {} alert(s) · {} stalled",
                    portfolio.hygiene_alerts.len(),
                    portfolio.wip_health.stalled_count
                ),
                detail: format!(
                    "Instructions {}/100 · {} inbox idea(s)",
                    ins.overall_score,
                    inbox_ideas.len()
                ),
            });
            if !experiences.is_empty() {
                capsules.push(EvidenceCapsuleDto {
                    kind: "experiences".to_string(),
                    label: format!("{} experience card(s)", experiences.len()),
                    detail: experiences
                        .first()
                        .map(|e| e.title.clone())
                        .unwrap_or_default(),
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
    if context_markdown.len() > max_chars {
        let mut cut = max_chars;
        while cut > 0 && !context_markdown.is_char_boundary(cut) {
            cut -= 1;
        }
        context_markdown.truncate(cut);
    }

    let mut hasher = Sha256::new();
    hasher.update(scenario.as_bytes());
    hasher.update(normalized_target_id.as_deref().unwrap_or("").as_bytes());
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
        target_id: normalized_target_id,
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
