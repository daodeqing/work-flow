use std::path::Path;

use chrono::Utc;
use rusqlite::Connection;

use crate::context::{inspect_health, summarize_budget};
use crate::dto::projects::{HandoffDto, ProjectDto};
use crate::dto::review::HandoffCapsuleDto;
use crate::error::WpResult;
use crate::handoffs::{inspect_project_git_status, list_recent_handoffs, sanitize_single_line};
use crate::projects::resolve_project;

pub const MAX_CAPSULE_CHARS: usize = 1800;
pub const MAX_CAPSULE_LINES: usize = 25;

pub fn generate_handoff_capsule(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    budget_threshold_tokens: usize,
    project_id_or_slug: &str,
) -> WpResult<HandoffCapsuleDto> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let recent = list_recent_handoffs(conn, &project.id, 1)?;
    let latest_handoff = recent.into_iter().next();

    let git_line = match inspect_project_git_status(&project) {
        Ok(st) if st.is_git_repo => {
            let branch = st.branch.as_deref().unwrap_or("unborn");
            if st.dirty {
                format!("Dirty: {} changed ({branch})", st.changed_files)
            } else {
                format!("Clean ({branch})")
            }
        }
        _ => "N/A".to_string(),
    };

    let health = inspect_health(
        data_root,
        &project.id,
        &project.slug,
        None,
        budget_threshold_tokens,
    )?;
    let budget = summarize_budget(&health);

    let capsule_text = format_capsule(&project, latest_handoff.as_ref(), &git_line, &budget);
    let line_count = capsule_text.lines().count();
    let char_count = capsule_text.chars().count();
    let est_tokens = crate::context::estimate_tokens(&capsule_text);

    Ok(HandoffCapsuleDto {
        project_id: project.id,
        slug: project.slug,
        capsule_text,
        line_count,
        char_count,
        est_tokens,
        generated_at: Utc::now().to_rfc3339(),
    })
}

pub fn format_capsule(
    project: &ProjectDto,
    latest_handoff: Option<&HandoffDto>,
    git_line: &str,
    budget: &crate::dto::context::ContextBudgetSummary,
) -> String {
    let stalled_suffix = if project.stalled {
        format!(" | STALLED {}d", project.stale_days)
    } else {
        String::new()
    };
    let header = format!(
        "# Capsule: {} ({}) | {}{}",
        sanitize_single_line(&project.name),
        project.slug,
        project.status.as_str(),
        stalled_suffix
    );
    let path_line = format!(
        "Path: {}",
        project
            .local_path
            .as_deref()
            .map(sanitize_single_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(unset)".to_string())
    );
    let next_line = format!(
        "Next: {}",
        project
            .next_action
            .as_deref()
            .map(sanitize_single_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(none)".to_string())
    );

    let mut summary_header = String::from("Latest: (no handoffs yet)");
    let mut summary_bullets: Vec<String> = Vec::new();
    let mut context_rows: Vec<String> = Vec::new();
    if let Some(h) = latest_handoff {
        let clean_date = sanitize_single_line(&h.created_at);
        let date = clean_date.get(..10).unwrap_or(&clean_date);
        summary_header = format!("Latest ({} @ {date}):", h.effective_client_label());
        for line in h.summary_lines.iter().take(5) {
            let clean = sanitize_single_line(line);
            if !clean.is_empty() {
                summary_bullets.push(format!("- {clean}"));
            }
        }
        if let Some(ctx) = h.context.as_ref() {
            if let Some(branch) = ctx
                .branch
                .as_deref()
                .map(sanitize_single_line)
                .filter(|s| !s.is_empty())
            {
                context_rows.push(format!("Branch: {}", truncate_chars(&branch, 120)));
            }
            let cmd = ctx
                .last_test_command
                .as_deref()
                .map(sanitize_single_line)
                .filter(|s| !s.is_empty());
            let res = ctx
                .last_test_result
                .as_deref()
                .map(sanitize_single_line)
                .filter(|s| !s.is_empty());
            match (cmd, res) {
                (Some(c), Some(r)) => {
                    context_rows.push(format!(
                        "Last Test: {} => {}",
                        truncate_chars(&c, 120),
                        truncate_chars(&r, 100)
                    ));
                }
                (Some(c), None) => {
                    context_rows.push(format!("Last Test Cmd: {}", truncate_chars(&c, 140)));
                }
                (None, Some(r)) => {
                    context_rows.push(format!("Last Test: {}", truncate_chars(&r, 140)));
                }
                (None, None) => {}
            }
            let files: Vec<String> = ctx
                .changed_files
                .iter()
                .map(|f| sanitize_single_line(f))
                .filter(|s| !s.is_empty())
                .take(5)
                .collect();
            if !files.is_empty() {
                context_rows.push(format!("Files: {}", truncate_chars(&files.join(", "), 180)));
            }
        }
    }

    let git_row = format!("Git: {}", sanitize_single_line(git_line));
    let cmd_row = project.quick_commands.first().map(|c| {
        format!(
            "Cmd: {}: `{}`",
            sanitize_single_line(&c.label),
            sanitize_single_line(&c.command)
        )
    });
    let slim_hint = if budget.needs_slimming {
        " - Slim recommended"
    } else {
        ""
    };
    let budget_row = format!(
        "Budget: ~{} tokens ({}d stale){slim_hint}",
        budget.est_tokens, budget.stale_days
    );

    let build_text = |bullets: &[String], next_s: &str, path_s: &str| -> String {
        let mut lines = vec![
            header.clone(),
            path_s.to_string(),
            next_s.to_string(),
            summary_header.clone(),
        ];
        lines.extend(bullets.iter().cloned());
        lines.extend(context_rows.iter().cloned());
        lines.push(git_row.clone());
        if let Some(ref cmd) = cmd_row {
            lines.push(cmd.clone());
        }
        lines.push(budget_row.clone());
        let joined = lines.join("\n");
        let capped: Vec<&str> = joined.split('\n').take(MAX_CAPSULE_LINES).collect();
        capped.join("\n")
    };

    let mut text = build_text(&summary_bullets, &next_line, &path_line);
    if text.chars().count() <= MAX_CAPSULE_CHARS {
        return text;
    }

    // Step 1: truncate summary bullets progressively
    let mut trimmed_bullets = summary_bullets;
    for max_len in [160usize, 80, 40] {
        for b in &mut trimmed_bullets {
            *b = truncate_chars(b, max_len);
        }
        text = build_text(&trimmed_bullets, &next_line, &path_line);
        if text.chars().count() <= MAX_CAPSULE_CHARS {
            return text;
        }
    }

    // Step 2: drop extra bullets down to 1 if still over
    while trimmed_bullets.len() > 1 {
        trimmed_bullets.pop();
        text = build_text(&trimmed_bullets, &next_line, &path_line);
        if text.chars().count() <= MAX_CAPSULE_CHARS {
            return text;
        }
    }

    // Step 3: truncate next_line / path_line if still over
    let next_trimmed = truncate_chars(&next_line, 240);
    let path_trimmed = truncate_chars(&path_line, 240);
    text = build_text(&trimmed_bullets, &next_trimmed, &path_trimmed);
    if text.chars().count() > MAX_CAPSULE_CHARS {
        text = truncate_chars(&text, MAX_CAPSULE_CHARS);
    }
    text
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}
