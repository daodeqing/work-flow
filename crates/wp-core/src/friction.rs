use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use chrono::Utc;
use rusqlite::Connection;

use crate::config::{system_home_dir, ResolvedClientRoots};
use crate::dto::common::ClientSource;
use crate::dto::intelligence::{
    ErrorTriageMatchDto, ErrorTriageRequest, ErrorTriageResponseDto, FrictionPatternDto,
    FrictionReportDto, SanitizeTextResponse, SessionSnippetHitDto, SimulateSkillTriggerRequest,
    SnippetSearchQuery, TaskRouteRecommendationDto, TaskRouteRequest,
};
use crate::dto::mcp::{MemorySearchScope, SearchMemoryInput};
use crate::dto::projects::ListProjectsQuery;
use crate::error::{WpError, WpResult};
use crate::habits::{compute_workflow_habits_readonly, ProjectPathMatcher};
use crate::projects::{list_projects_raw, resolve_project};
use crate::relay_sync::{collect_sensitive_paths, sanitize_for_relay_counted};
use crate::search::search_memory;
use crate::sessions::truncate_chars;
use crate::skill_intel::simulate_skill_trigger;

pub fn distill_friction_patterns(
    conn: &Connection,
    limit_sessions: usize,
) -> WpResult<FrictionReportDto> {
    let clamped = limit_sessions.clamp(5, 200) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, client, substr(body_text, 1, 65536)
         FROM sessions
         ORDER BY COALESCE(session_updated_at, indexed_at) DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map([clamped], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;

    struct Bucket<'a> {
        id: &'a str,
        category: &'a str,
        summary: &'a str,
        draft_rule: &'a str,
        keywords: &'a [&'a str],
    }

    let buckets = [
        Bucket {
            id: "scope-drift",
            category: "scope_drift",
            summary: "Agent touched unintended files or drifted outside requested scope",
            draft_rule: "Before editing files, list exact target files and avoid unrelated refactors.",
            keywords: &["别改", "不要改", "wrong file", "do not touch", "don't touch", "out of scope"],
        },
        Bucket {
            id: "build-loop",
            category: "build_loop",
            summary: "Repeated compile, lint, or test retries without narrowing root cause",
            draft_rule: "After a check fails twice on the same symbol, inspect the exact definition before retrying.",
            keywords: &["clippy", "compile error", "cargo check", "again", "重试", "报错", "失败"],
        },
        Bucket {
            id: "ui-overflow",
            category: "style_violation",
            summary: "UI overflow, verbose button labels, or forbidden CSS effects detected",
            draft_rule: "Keep action button labels concise (<=20 chars median) and verify narrow viewport zero-overflow.",
            keywords: &["overflow", "溢出", "backdrop-blur", "文字墙", "太长"],
        },
        Bucket {
            id: "instruction-ignored",
            category: "instruction_ignored",
            summary: "Repeated user correction for ignored conventions or format constraints",
            draft_rule: "Re-read workspace rules and match existing project conventions before finalizing.",
            keywords: &["wrong", "stop", "不要", "错了", "不对", "roll back", "回滚"],
        },
    ];

    #[derive(Default)]
    struct Acc {
        occurrences: u32,
        clients: BTreeSet<ClientSource>,
        samples: Vec<String>,
    }

    let mut acc_map: HashMap<&str, Acc> = HashMap::new();
    let mut scanned = 0u32;

    for row in rows {
        let (_id, client_str, body) = row?;
        scanned += 1;
        let client = ClientSource::from_db_str(&client_str).unwrap_or(ClientSource::Manual);
        for line in body.lines().take(200) {
            let trimmed = line.trim();
            let char_count = trimmed.chars().count();
            if !(2..=280).contains(&char_count) {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            for b in &buckets {
                if b.keywords.iter().any(|k| lower.contains(k)) {
                    let acc = acc_map.entry(b.id).or_default();
                    acc.occurrences += 1;
                    acc.clients.insert(client);
                    if acc.samples.len() < 3 {
                        let excerpt = truncate_chars(trimmed, 140);
                        if !acc.samples.contains(&excerpt) {
                            acc.samples.push(excerpt);
                        }
                    }
                    break;
                }
            }
        }
    }

    let mut patterns: Vec<FrictionPatternDto> = buckets
        .iter()
        .filter_map(|b| {
            let acc = acc_map.remove(b.id)?;
            if acc.occurrences == 0 {
                return None;
            }
            Some(FrictionPatternDto {
                id: b.id.to_string(),
                category: b.category.to_string(),
                pattern_summary: b.summary.to_string(),
                occurrences: acc.occurrences,
                affected_clients: acc.clients.into_iter().collect(),
                sample_excerpts: acc.samples,
                draft_rule: b.draft_rule.to_string(),
            })
        })
        .collect();

    patterns.sort_by_key(|a| std::cmp::Reverse(a.occurrences));

    Ok(FrictionReportDto {
        generated_at: Utc::now().to_rfc3339(),
        scanned_sessions: scanned,
        patterns,
    })
}

pub fn search_session_snippets(
    conn: &Connection,
    query: SnippetSearchQuery,
) -> WpResult<Vec<SessionSnippetHitDto>> {
    let limit = query.limit.unwrap_or(30).clamp(1, 100);
    let projects = list_projects_raw(conn, 7, ListProjectsQuery::default())?;
    let mut proj_matcher = ProjectPathMatcher::new(&projects);
    let q_lower = query.q.trim().to_ascii_lowercase();
    let lang_filter = query
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let kind_filter = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let client_filter = query.client.map(|c| c.as_str().to_string());

    let mut stmt = conn.prepare(
        "SELECT sn.id, sn.session_id, sn.client, s.title, sn.workspace_path,
                sn.language, sn.kind, sn.content, sn.session_updated_at
         FROM session_snippets sn
         JOIN sessions s ON s.id = sn.session_id
         ORDER BY COALESCE(sn.session_updated_at, '') DESC
         LIMIT 500",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, Option<String>>(8)?,
        ))
    })?;

    let mut hits = Vec::new();
    for row in rows {
        let (id, session_id, client_str, session_title, ws, lang, kind, content, ts) = row?;
        if let Some(ref cf) = client_filter {
            if &client_str != cf {
                continue;
            }
        }
        if let Some(ref lf) = lang_filter {
            if lang.to_ascii_lowercase() != *lf {
                continue;
            }
        }
        if let Some(ref kf) = kind_filter {
            if kind.to_ascii_lowercase() != *kf {
                continue;
            }
        }
        if !q_lower.is_empty()
            && !content.to_ascii_lowercase().contains(&q_lower)
            && !session_title.to_ascii_lowercase().contains(&q_lower)
        {
            continue;
        }
        let client = ClientSource::from_db_str(&client_str).unwrap_or(ClientSource::Manual);
        let project_name = proj_matcher
            .match_workspace(ws.as_deref())
            .map(|p| p.name.clone());
        hits.push(SessionSnippetHitDto {
            id,
            session_id,
            client,
            session_title,
            workspace_path: ws,
            project_name,
            language: lang,
            kind,
            content,
            timestamp: ts,
        });
        if hits.len() >= limit {
            break;
        }
    }

    Ok(hits)
}

pub fn sanitize_text_with_paths(text: &str, sensitive_paths: &[String]) -> SanitizeTextResponse {
    let (sanitized, redactions_count) = sanitize_for_relay_counted(text, sensitive_paths);
    SanitizeTextResponse {
        sanitized,
        redactions_count,
    }
}

pub fn sanitize_text(conn: &Connection, data_root: &Path, text: &str) -> SanitizeTextResponse {
    let projects = list_projects_raw(conn, 7, ListProjectsQuery::default()).unwrap_or_default();
    let mut paths = collect_sensitive_paths(data_root, &projects);
    if let Some(home) = system_home_dir() {
        let hs = home.to_string_lossy().into_owned();
        if !paths.contains(&hs) {
            paths.push(hs);
        }
    }
    sanitize_text_with_paths(text, &paths)
}

pub fn triage_error(
    conn: &Connection,
    data_root: &Path,
    stale_days: u32,
    req: ErrorTriageRequest,
) -> WpResult<ErrorTriageResponseDto> {
    let raw_err = req.error_text.trim();
    if raw_err.is_empty() {
        return Err(WpError::Validation(
            "error_text cannot be empty".to_string(),
        ));
    }

    // Sanitize first so local usernames, absolute paths, and secrets never leak into query_terms.
    let sanitized = sanitize_text(conn, data_root, raw_err).sanitized;

    const GENERIC_ERR_WORDS: &[&str] = &[
        "error",
        "failed",
        "failure",
        "exception",
        "panic",
        "panicked",
        "traceback",
        "stack",
        "trace",
        "local-path",
        "redacted_gh_token",
        "redacted_api_key",
        "redacted_aws_key",
        "redacted_token",
        "redacted_private_key",
    ];

    let mut specific_terms = Vec::new();
    let mut fallback_terms = Vec::new();
    let mut seen_lower = std::collections::HashSet::new();

    for raw_tok in sanitized
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != ':' && c != '-')
        .map(|w| w.trim_matches(|c: char| c == ':' || c == '-' || c == '_'))
    {
        let char_count = raw_tok.chars().count();
        let valid_len =
            (raw_tok.is_ascii() && char_count >= 4) || (!raw_tok.is_ascii() && char_count >= 2);
        if !valid_len {
            continue;
        }
        let lower = raw_tok.to_ascii_lowercase();
        if lower.starts_with("redacted_") || lower == "local-path" {
            continue;
        }
        if !seen_lower.insert(lower.clone()) {
            continue;
        }
        if GENERIC_ERR_WORDS.contains(&lower.as_str()) {
            fallback_terms.push(raw_tok.to_string());
        } else {
            specific_terms.push(raw_tok.to_string());
        }
    }

    let mut query_terms = specific_terms;
    for fb in fallback_terms {
        if query_terms.len() >= 5 {
            break;
        }
        query_terms.push(fb);
    }
    query_terms.truncate(5);

    let mut local_matches = Vec::new();
    let search_q = if query_terms.is_empty() {
        truncate_chars(&sanitized, 40)
    } else {
        query_terms
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };

    if !search_q.is_empty() {
        let mut mem_hits = search_memory(
            conn,
            data_root,
            stale_days,
            SearchMemoryInput {
                query: search_q.clone(),
                scope: Some(MemorySearchScope::All),
                project_id: req.project_id.clone(),
                limit: Some(8),
            },
        )?
        .hits;
        if mem_hits.is_empty() && query_terms.len() > 1 {
            for term in query_terms.iter().take(3) {
                let extra = search_memory(
                    conn,
                    data_root,
                    stale_days,
                    SearchMemoryInput {
                        query: term.clone(),
                        scope: Some(MemorySearchScope::All),
                        project_id: req.project_id.clone(),
                        limit: Some(5),
                    },
                )?
                .hits;
                if !extra.is_empty() {
                    mem_hits = extra;
                    break;
                }
            }
        }
        for h in mem_hits {
            local_matches.push(ErrorTriageMatchDto {
                source_type: h.source_type,
                title: h.project_slug.unwrap_or_else(|| "Memory hit".to_string()),
                project_name: None,
                client: None,
                timestamp: h.timestamp,
                excerpt: h.snippet,
                session_id: None,
            });
        }

        let mut snip_hits = Vec::new();
        let snip_queries: Vec<String> = if query_terms.is_empty() {
            vec![search_q]
        } else {
            query_terms.iter().take(3).cloned().collect()
        };
        for sq in snip_queries {
            let found = search_session_snippets(
                conn,
                SnippetSearchQuery {
                    q: sq,
                    limit: Some(5),
                    ..Default::default()
                },
            )?;
            if !found.is_empty() {
                snip_hits = found;
                break;
            }
        }
        for sh in snip_hits {
            local_matches.push(ErrorTriageMatchDto {
                source_type: "snippet".to_string(),
                title: sh.session_title,
                project_name: sh.project_name,
                client: Some(sh.client),
                timestamp: sh.timestamp,
                excerpt: truncate_chars(&sh.content, 220),
                session_id: Some(sh.session_id),
            });
        }
    }

    let suggested_ai_prompt = format!(
        "Diagnose this sanitized error concisely (root cause + exact minimal fix):\n```\n{}\n```",
        truncate_chars(&sanitized, 1500)
    );

    Ok(ErrorTriageResponseDto {
        query_terms,
        local_matches,
        sanitized_error_text: sanitized,
        suggested_ai_prompt,
    })
}

pub fn recommend_task_route(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_days: u32,
    req: TaskRouteRequest,
) -> WpResult<TaskRouteRecommendationDto> {
    let desc = req.task_description.trim();
    if desc.is_empty() {
        return Err(WpError::Validation(
            "task_description cannot be empty".to_string(),
        ));
    }
    let lower = desc.to_ascii_lowercase();
    let task_category = if lower.contains("bug")
        || lower.contains("fix")
        || lower.contains("debug")
        || lower.contains("修")
    {
        "debugging"
    } else if lower.contains("ui")
        || lower.contains("css")
        || lower.contains("react")
        || lower.contains("前端")
    {
        "frontend_ui"
    } else if lower.contains("refactor")
        || lower.contains("arch")
        || lower.contains("重构")
        || lower.contains("设计")
    {
        "architecture"
    } else if lower.contains("test") || lower.contains("e2e") || lower.contains("测试") {
        "verification"
    } else {
        "implementation"
    };

    let habits = compute_workflow_habits_readonly(conn, data_root, roots, stale_days, 30)?;
    let mut recommended_client = habits.dominant_client.unwrap_or(ClientSource::Codex);
    let mut recommended_model = habits
        .dominant_model
        .clone()
        .unwrap_or_else(|| "gpt-5.4".to_string());
    let mut fallback_model = habits.model_roi.get(1).map(|m| m.model.clone());
    let mut rationale = Vec::new();

    if let Some(ref pid) = req.project_id {
        if let Ok(proj) = resolve_project(conn, stale_days, pid) {
            if let Some(row) = habits
                .project_model_matrix
                .iter()
                .find(|r| r.project_id == proj.id)
            {
                if let Some(dc) = row.dominant_client {
                    recommended_client = dc;
                }
                if let Some(ref dm) = row.dominant_model {
                    recommended_model = dm.clone();
                    rationale.push(format!(
                        "Project '{}' historically favors {} ({} sessions).",
                        proj.name, dm, row.total_sessions
                    ));
                }
            }
        }
    }

    if !req.available_models.is_empty() && !req.available_models.contains(&recommended_model) {
        if let Some(first_avail) = req.available_models.first() {
            fallback_model = Some(recommended_model.clone());
            recommended_model = first_avail.clone();
        }
    }

    let trigger_sim = simulate_skill_trigger(
        conn,
        data_root,
        roots,
        SimulateSkillTriggerRequest {
            prompt: desc.to_string(),
            client: Some(recommended_client),
        },
    )?;
    let recommended_skills: Vec<String> = trigger_sim
        .matches
        .into_iter()
        .take(3)
        .map(|m| m.slug)
        .collect();

    if rationale.is_empty() {
        rationale.push(format!(
            "Matched category '{task_category}' with your top active client ({}).",
            recommended_client.as_str()
        ));
    }
    if !recommended_skills.is_empty() {
        rationale.push(format!(
            "Suggested skills: {}",
            recommended_skills.join(", ")
        ));
    }

    let opening_prompt = format!(
        "Task ({task_category}): {desc}\nConstraints: Keep diffs minimal, preserve existing conventions, and run relevant verification before reporting done."
    );

    Ok(TaskRouteRecommendationDto {
        task_category: task_category.to_string(),
        recommended_client,
        recommended_model,
        fallback_model,
        recommended_skills,
        rationale,
        opening_prompt,
    })
}
