use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use chrono::Utc;
use rusqlite::Connection;
use walkdir::WalkDir;

use crate::config::{system_home_dir, ResolvedClientRoots};
use crate::dto::common::ClientSource;
use crate::dto::intelligence::{
    ErrorTriageMatchDto, ErrorTriageRequest, ErrorTriageResponseDto, FrictionPatternDto,
    FrictionReportDto, IdeaProjectMatchDto, IdeaRadarResponseDto, SanitizeTextResponse,
    SecretScanFindingDto, SecretScanResponseDto, SessionSnippetHitDto, SimulateSkillTriggerRequest,
    SnippetSearchQuery, TaskRouteRecommendationDto, TaskRouteRequest,
};
use crate::dto::mcp::{MemorySearchScope, SearchMemoryInput};
use crate::dto::projects::ListProjectsQuery;
use crate::error::{WpError, WpResult};
use crate::habits::{compute_workflow_habits, match_workspace_to_project};
use crate::ideas::list_ideas;
use crate::projects::{list_projects, resolve_project};
use crate::relay_sync::{collect_sensitive_paths, sanitize_for_relay};
use crate::search::search_memory;
use crate::skill_intel::simulate_skill_trigger;

pub fn distill_friction_patterns(
    conn: &Connection,
    limit_sessions: usize,
) -> WpResult<FrictionReportDto> {
    let clamped = limit_sessions.clamp(5, 200) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, client, body_text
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
            if trimmed.len() < 4 || trimmed.len() > 280 {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            for b in &buckets {
                if b.keywords.iter().any(|k| lower.contains(k)) {
                    let acc = acc_map.entry(b.id).or_default();
                    acc.occurrences += 1;
                    acc.clients.insert(client);
                    if acc.samples.len() < 3 {
                        let excerpt: String = trimmed.chars().take(140).collect();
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

pub fn compute_idea_radar(conn: &Connection, stale_days: u32) -> WpResult<IdeaRadarResponseDto> {
    let projects = list_projects(conn, stale_days, ListProjectsQuery::default())?;
    let ideas = list_ideas(
        conn,
        crate::dto::ideas::ListIdeasQuery {
            status: Some(crate::dto::common::IdeaStatus::Inbox),
            limit: Some(100),
            ..Default::default()
        },
    )?;

    let mut matches = Vec::with_capacity(ideas.len());
    for idea in &ideas {
        let text = format!(
            "{} {} {} {}",
            idea.title,
            idea.body,
            idea.tags.join(" "),
            idea.project_hint.as_deref().unwrap_or("")
        )
        .to_ascii_lowercase();

        let triage_kind = if text.contains("bug")
            || text.contains("fix")
            || text.contains("error")
            || text.contains("报错")
        {
            "bug"
        } else if text.contains("rule")
            || text.contains("agents.md")
            || text.contains("规范")
            || text.contains("规则")
        {
            "rule_idea"
        } else if text.contains("skill") || text.contains("技能") {
            "skill_idea"
        } else if text.contains("feat")
            || text.contains("add")
            || text.contains("支持")
            || text.contains("新增")
        {
            "feature"
        } else {
            "general"
        };

        let mut best_proj = None;
        let mut best_score = 0.0f64;
        for p in &projects {
            let mut score = 0.0f64;
            if idea.project_id.as_deref() == Some(p.id.as_str())
                || idea.project_hint.as_deref().is_some_and(|h| {
                    h.eq_ignore_ascii_case(&p.slug) || h.eq_ignore_ascii_case(&p.name)
                })
            {
                score += 0.9;
            }
            if text.contains(&p.slug.to_ascii_lowercase()) {
                score += 0.55;
            }
            if p.name.len() >= 3 && text.contains(&p.name.to_ascii_lowercase()) {
                score += 0.55;
            }
            if let Some(ref desc) = p.description {
                for w in desc
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .filter(|w| w.len() >= 4)
                {
                    if text.contains(w) {
                        score += 0.12;
                    }
                }
            }
            let capped = score.min(1.0);
            if capped > best_score {
                best_score = capped;
                best_proj = Some(p);
            }
        }

        let (action_hint, rationale) = if triage_kind == "rule_idea" {
            (
                "promote_to_rule",
                "Looks like a reusable engineering rule candidate.".to_string(),
            )
        } else if let Some(p) = best_proj.filter(|_| best_score >= 0.35) {
            (
                "attach_to_project",
                format!(
                    "Matches project '{}' ({:.0}% match).",
                    p.name,
                    best_score * 100.0
                ),
            )
        } else {
            (
                "incubate_new",
                "No strong match with existing active projects; good candidate to incubate."
                    .to_string(),
            )
        };

        let matched = best_proj.filter(|_| best_score >= 0.35);
        matches.push(IdeaProjectMatchDto {
            idea_id: idea.id.clone(),
            idea_title: idea.title.clone(),
            idea_status: idea.status.as_str().to_string(),
            triage_kind: triage_kind.to_string(),
            recommended_project_id: matched.map(|p| p.id.clone()),
            recommended_project_name: matched.map(|p| p.name.clone()),
            match_score: (best_score * 100.0).round() / 100.0,
            rationale,
            action_hint: action_hint.to_string(),
        });
    }

    Ok(IdeaRadarResponseDto {
        generated_at: Utc::now().to_rfc3339(),
        total_inbox_ideas: ideas.len(),
        matches,
    })
}

pub fn search_session_snippets(
    conn: &Connection,
    query: SnippetSearchQuery,
) -> WpResult<Vec<SessionSnippetHitDto>> {
    let limit = query.limit.unwrap_or(30).clamp(1, 100);
    let projects = list_projects(conn, 7, ListProjectsQuery::default())?;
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
        let project_name =
            match_workspace_to_project(ws.as_deref(), &projects).map(|p| p.name.clone());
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
    let mut out = sanitize_for_relay(text, sensitive_paths);
    let mut redactions = if out != text { 1 } else { 0 };

    let prefixes: [(&str, usize, &str); 5] = [
        ("ghp_", 16, "[REDACTED_GH_TOKEN]"),
        ("gho_", 16, "[REDACTED_GH_TOKEN]"),
        ("github_pat_", 16, "[REDACTED_GH_TOKEN]"),
        ("sk-", 18, "[REDACTED_API_KEY]"),
        ("AKIA", 14, "[REDACTED_AWS_KEY]"),
    ];

    for (prefix, min_tail, replacement) in prefixes {
        let mut cursor = 0usize;
        let mut next = String::with_capacity(out.len());
        let mut changed = false;
        while let Some(pos) = out[cursor..].find(prefix) {
            let start = cursor + pos;
            let tail_start = start + prefix.len();
            let tail_len = out[tail_start..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .count();
            if tail_len >= min_tail {
                next.push_str(&out[cursor..start]);
                next.push_str(replacement);
                let byte_len: usize = out[tail_start..]
                    .chars()
                    .take(tail_len)
                    .map(char::len_utf8)
                    .sum();
                cursor = tail_start + byte_len;
                redactions += 1;
                changed = true;
            } else {
                next.push_str(&out[cursor..tail_start]);
                cursor = tail_start;
            }
        }
        if changed {
            next.push_str(&out[cursor..]);
            out = next;
        }
    }

    let pem_marker = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
    if out.contains(&pem_marker)
        || out.contains("-----BEGIN RSA")
        || out.contains("-----BEGIN OPENSSH")
    {
        out = out
            .lines()
            .map(|l| {
                if l.contains("-----BEGIN") || l.contains("PRIVATE KEY") {
                    "[REDACTED_PRIVATE_KEY]"
                } else {
                    l
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        redactions += 1;
    }

    SanitizeTextResponse {
        sanitized: out,
        redactions_count: redactions,
    }
}

pub fn sanitize_text(conn: &Connection, data_root: &Path, text: &str) -> SanitizeTextResponse {
    let projects = list_projects(conn, 7, ListProjectsQuery::default()).unwrap_or_default();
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
    let query_terms: Vec<String> = raw_err
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != ':' && c != '-')
        .map(str::trim)
        .filter(|w| w.len() >= 4)
        .take(5)
        .map(ToOwned::to_owned)
        .collect();

    let mut local_matches = Vec::new();
    let search_q = if query_terms.is_empty() {
        raw_err.chars().take(40).collect::<String>()
    } else {
        query_terms
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };

    if !search_q.is_empty() {
        let mem = search_memory(
            conn,
            data_root,
            stale_days,
            SearchMemoryInput {
                query: search_q.clone(),
                scope: Some(MemorySearchScope::All),
                project_id: req.project_id.clone(),
                limit: Some(8),
            },
        )?;
        for h in mem.hits {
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

        let snip_hits = search_session_snippets(
            conn,
            SnippetSearchQuery {
                q: query_terms.first().cloned().unwrap_or(search_q),
                limit: Some(5),
                ..Default::default()
            },
        )?;
        for sh in snip_hits {
            local_matches.push(ErrorTriageMatchDto {
                source_type: "snippet".to_string(),
                title: sh.session_title,
                project_name: sh.project_name,
                client: Some(sh.client),
                timestamp: sh.timestamp,
                excerpt: sh.content.chars().take(220).collect(),
                session_id: Some(sh.session_id),
            });
        }
    }

    let sanitized = sanitize_text(conn, data_root, raw_err).sanitized;
    let suggested_ai_prompt = format!(
        "Diagnose this sanitized error concisely (root cause + exact minimal fix):\n```\n{}\n```",
        sanitized.chars().take(1500).collect::<String>()
    );

    Ok(ErrorTriageResponseDto {
        query_terms,
        local_matches,
        sanitized_error_text: sanitized,
        suggested_ai_prompt,
    })
}

pub fn scan_project_secrets(
    conn: &Connection,
    stale_days: u32,
    project_id_or_slug: &str,
) -> WpResult<SecretScanResponseDto> {
    let project = resolve_project(conn, stale_days, project_id_or_slug)?;
    let Some(ref raw_path) = project.local_path else {
        return Ok(SecretScanResponseDto {
            project_id: project.id,
            scanned_files: 0,
            passed: true,
            findings: Vec::new(),
        });
    };
    let root = Path::new(raw_path);
    if !root.is_dir() {
        return Ok(SecretScanResponseDto {
            project_id: project.id,
            scanned_files: 0,
            passed: true,
            findings: Vec::new(),
        });
    }

    let pem_marker = ["-----BEGIN ", "RSA PRIVATE KEY-----"].concat();
    let openssh_marker = ["-----BEGIN ", "OPENSSH PRIVATE KEY-----"].concat();
    let pat_prefixes = ["ghp_", "gho_", "sk-"];

    let mut scanned_files = 0usize;
    let mut findings = Vec::new();

    for entry in WalkDir::new(root)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "target" | "node_modules" | "dist" | "dist-relay" | ".venv"
            )
        })
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if scanned_files >= 500 {
            break;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > 256 * 1024 {
            continue;
        }
        let Ok(raw) = fs::read(entry.path()) else {
            continue;
        };
        if raw.iter().take(1024).any(|&b| b == 0) {
            continue;
        }
        scanned_files += 1;
        let text = String::from_utf8_lossy(&raw);
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap_or_else(|_| entry.path())
            .to_string_lossy()
            .replace('\\', "/");

        for (idx, line) in text.lines().enumerate() {
            if line.contains("SYNTHETIC_FIXTURE_ONLY") {
                continue;
            }
            let rule = if line.contains(&pem_marker) || line.contains(&openssh_marker) {
                Some("PRIVATE_KEY_BLOCK")
            } else if pat_prefixes.iter().any(|p| {
                line.find(p).is_some_and(|pos| {
                    line[pos + p.len()..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                        .count()
                        >= 20
                })
            }) {
                Some("API_TOKEN_PREFIX")
            } else {
                None
            };

            if let Some(r_name) = rule {
                findings.push(SecretScanFindingDto {
                    file: rel.clone(),
                    line: idx + 1,
                    rule: r_name.to_string(),
                    excerpt: "<redacted match>".to_string(),
                });
                if findings.len() >= 30 {
                    break;
                }
            }
        }
    }

    Ok(SecretScanResponseDto {
        project_id: project.id,
        scanned_files,
        passed: findings.is_empty(),
        findings,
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

    let habits = compute_workflow_habits(conn, data_root, roots, stale_days, 30)?;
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
