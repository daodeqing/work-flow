use std::collections::HashSet;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

use crate::analytics::global_analytics;
use crate::config::{system_home_dir, ResolvedClientRoots};
use crate::dto::common::IdeaStatus;
use crate::dto::ideas::IdeaDto;
use crate::dto::mcp::GetWorkflowBriefInput;
use crate::dto::projects::{ListProjectsQuery, ProjectDto};
use crate::dto::relay::{
    RelayIdeaDto, RelayNoteDto, RelayProjectSnapshot, RelaySyncRequest, RelaySyncResponse,
    RelaySyncResultDto, RelayWorkflowBriefSnapshot,
};
use crate::error::WpResult;
use crate::ideas::upsert_remote_idea_in_tx;
use crate::project_advisor::get_workflow_brief;
use crate::projects::list_projects;

const RELAY_LAST_SEQ_KEY: &str = "relay_last_seq";
const RELAY_LAST_SYNCED_AT_KEY: &str = "relay_last_synced_at";
pub const LOCAL_IDEA_SYNC_BATCH_SIZE: usize = 100;

pub fn get_relay_last_seq(conn: &Connection) -> WpResult<i64> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM sync_meta WHERE key = ?1",
            [RELAY_LAST_SEQ_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0)
        .max(0))
}

pub fn set_relay_last_seq(conn: &Connection, seq: i64, now: &str) -> WpResult<()> {
    conn.execute(
        "INSERT INTO sync_meta (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![RELAY_LAST_SEQ_KEY, seq.max(0).to_string(), now],
    )?;
    conn.execute(
        "INSERT INTO sync_meta (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![RELAY_LAST_SYNCED_AT_KEY, now, now],
    )?;
    Ok(())
}

fn push_path_variants(out: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    if trimmed.len() < 3 {
        return;
    }
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    for candidate in [
        stripped.to_string(),
        stripped.replace('\\', "/"),
        stripped.replace('/', "\\"),
    ] {
        if candidate.len() >= 3 && seen.insert(candidate.clone()) {
            out.push(candidate);
        }
    }
}

pub fn collect_sensitive_paths(data_root: &Path, projects: &[ProjectDto]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(home) = system_home_dir() {
        push_path_variants(&mut out, &mut seen, &home.to_string_lossy());
        if let Ok(canon) = std::fs::canonicalize(&home) {
            push_path_variants(&mut out, &mut seen, &canon.to_string_lossy());
        }
    }
    push_path_variants(&mut out, &mut seen, &data_root.to_string_lossy());
    if let Ok(canon) = std::fs::canonicalize(data_root) {
        push_path_variants(&mut out, &mut seen, &canon.to_string_lossy());
    }
    for p in projects {
        if let Some(ref lp) = p.local_path {
            push_path_variants(&mut out, &mut seen, lp);
            if let Ok(canon) = std::fs::canonicalize(lp) {
                push_path_variants(&mut out, &mut seen, &canon.to_string_lossy());
            }
        }
    }

    // Replace longest paths first so project subpaths are stripped before parent home dirs.
    out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    out
}

pub fn sanitize_for_relay(text: &str, sensitive_paths: &[String]) -> String {
    sanitize_for_relay_counted(text, sensitive_paths).0
}

pub fn sanitize_for_external_decision(
    raw: &str,
    data_root: &Path,
    project_paths: &[String],
) -> String {
    let mut sensitive = Vec::new();
    let mut seen = HashSet::new();
    if let Some(home) = system_home_dir() {
        push_path_variants(&mut sensitive, &mut seen, &home.to_string_lossy());
        if let Ok(canon) = std::fs::canonicalize(&home) {
            push_path_variants(&mut sensitive, &mut seen, &canon.to_string_lossy());
        }
    }
    push_path_variants(&mut sensitive, &mut seen, &data_root.to_string_lossy());
    if let Ok(canon) = std::fs::canonicalize(data_root) {
        push_path_variants(&mut sensitive, &mut seen, &canon.to_string_lossy());
    }
    for p in project_paths {
        push_path_variants(&mut sensitive, &mut seen, p);
        if let Ok(canon) = std::fs::canonicalize(p) {
            push_path_variants(&mut sensitive, &mut seen, &canon.to_string_lossy());
        }
    }
    sensitive.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));

    let cleaned = sanitize_for_relay(raw, &sensitive);
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= 4000 {
        trimmed.to_string()
    } else {
        trimmed.chars().take(4000).collect()
    }
}

pub(crate) fn sanitize_for_relay_counted(
    text: &str,
    sensitive_paths: &[String],
) -> (String, usize) {
    let mut current = text.to_string();
    let mut redactions = 0usize;

    for needle in sensitive_paths {
        if needle.is_empty() {
            continue;
        }
        let (replaced, count) = replace_path_prefix_counted(&current, needle, "[local-path]");
        if count > 0 {
            current = replaced;
            redactions += count;
        }
    }

    let (after_win, win_count) = scrub_windows_drive_paths(&current);
    if win_count > 0 {
        current = after_win;
        redactions += win_count;
    }

    let (after_unix, unix_count) = scrub_unix_home_paths(&current);
    if unix_count > 0 {
        current = after_unix;
        redactions += unix_count;
    }

    let (after_tokens, tok_count) = scrub_secret_tokens(&current);
    if tok_count > 0 {
        current = after_tokens;
        redactions += tok_count;
    }

    (current, redactions)
}

fn replace_path_prefix_counted(haystack: &str, needle: &str, replacement: &str) -> (String, usize) {
    #[cfg(windows)]
    {
        let lower_hay = haystack.to_ascii_lowercase();
        let lower_needle = needle.to_ascii_lowercase();
        if !lower_hay.contains(&lower_needle) {
            return (haystack.to_string(), 0);
        }
        let mut out = String::with_capacity(haystack.len());
        let mut cursor = 0;
        let mut count = 0usize;
        while cursor < haystack.len() {
            if let Some(rel) = lower_hay[cursor..].find(&lower_needle) {
                let abs = cursor + rel;
                // Only slice on valid UTF-8 char boundaries in original haystack.
                if haystack.is_char_boundary(abs)
                    && haystack.is_char_boundary(abs + lower_needle.len())
                {
                    out.push_str(&haystack[cursor..abs]);
                    out.push_str(replacement);
                    cursor = abs + lower_needle.len();
                    count += 1;
                    continue;
                }
            }
            out.push_str(&haystack[cursor..]);
            break;
        }
        (out, count)
    }
    #[cfg(not(windows))]
    {
        let count = haystack.matches(needle).count();
        if count == 0 {
            (haystack.to_string(), 0)
        } else {
            (haystack.replace(needle, replacement), count)
        }
    }
}

fn is_path_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\''
                | '`'
                | '<'
                | '>'
                | '|'
                | ')'
                | ']'
                | '}'
                | ','
                | ';'
                | '，'
                | '。'
                | '；'
                | '）'
                | '】'
                | '》'
                | '、'
        )
}

fn trim_trailing_path_punct(s: &str) -> usize {
    let mut end = s.len();
    while end > 0 {
        let Some(ch) = s[..end].chars().next_back() else {
            break;
        };
        if matches!(ch, '.' | ':' | '!' | '?') {
            end -= ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn scrub_windows_drive_paths(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut count = 0usize;
    let mut cursor = 0usize;
    let bytes = text.as_bytes();

    while cursor < text.len() {
        let rest = &text[cursor..];
        let prev_char = text[..cursor].chars().next_back();
        let boundary_ok =
            prev_char.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != ':');

        let prefix_len = if boundary_ok && rest.starts_with(r"\\?\") && rest.len() >= 7 {
            let b = rest.as_bytes();
            if b[4].is_ascii_alphabetic() && b[5] == b':' && (b[6] == b'\\' || b[6] == b'/') {
                Some(7usize)
            } else {
                None
            }
        } else if boundary_ok && rest.len() >= 3 {
            let b = rest.as_bytes();
            if b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
                Some(3usize)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(plen) = prefix_len {
            let tail = &rest[plen..];
            let raw_tail_end = tail
                .char_indices()
                .find(|(_, c)| is_path_delimiter(*c))
                .map(|(idx, _)| idx)
                .unwrap_or(tail.len());
            let clean_tail_end = trim_trailing_path_punct(&tail[..raw_tail_end]);
            if clean_tail_end > 0 {
                out.push_str("[local-path]");
                cursor += plen + clean_tail_end;
                count += 1;
                continue;
            }
        }

        // Advance by one full UTF-8 character safely.
        let ch = rest.chars().next().expect("cursor < text.len()");
        let next = cursor + ch.len_utf8();
        debug_assert!(next <= bytes.len());
        out.push(ch);
        cursor = next;
    }

    (out, count)
}

fn scrub_unix_home_paths(text: &str) -> (String, usize) {
    const PREFIXES: [&str; 3] = ["/Users/", "/home/", "/root/"];
    let mut out = String::with_capacity(text.len());
    let mut count = 0usize;
    let mut cursor = 0usize;

    while cursor < text.len() {
        let rest = &text[cursor..];
        let prev_char = text[..cursor].chars().next_back();
        let boundary_ok = prev_char.is_none_or(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '=' | '"' | '\'' | '`' | '(' | '[' | '{' | ':' | ',' | ';' | '：' | '（' | '【'
                )
        });

        let matched_prefix = if boundary_ok {
            PREFIXES.iter().copied().find(|p| rest.starts_with(p))
        } else {
            None
        };

        if let Some(prefix) = matched_prefix {
            let tail = &rest[prefix.len()..];
            let raw_tail_end = tail
                .char_indices()
                .find(|(_, c)| is_path_delimiter(*c))
                .map(|(idx, _)| idx)
                .unwrap_or(tail.len());
            let clean_tail_end = trim_trailing_path_punct(&tail[..raw_tail_end]);
            if clean_tail_end > 0 {
                out.push_str("[local-path]");
                cursor += prefix.len() + clean_tail_end;
                count += 1;
                continue;
            }
        }

        let ch = rest.chars().next().expect("cursor < text.len()");
        out.push(ch);
        cursor += ch.len_utf8();
    }

    (out, count)
}

fn is_token_word_boundary(text: &str, start: usize) -> bool {
    text[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
}

fn scrub_secret_tokens(text: &str) -> (String, usize) {
    let mut out = text.to_string();
    let mut redactions = 0usize;

    let prefixes: [(&str, usize, &str); 15] = [
        ("github_pat_", 16, "[REDACTED_GH_TOKEN]"),
        ("ghp_", 16, "[REDACTED_GH_TOKEN]"),
        ("gho_", 16, "[REDACTED_GH_TOKEN]"),
        ("ghu_", 16, "[REDACTED_GH_TOKEN]"),
        ("ghs_", 16, "[REDACTED_GH_TOKEN]"),
        ("ghr_", 16, "[REDACTED_GH_TOKEN]"),
        ("sk-", 16, "[REDACTED_API_KEY]"),
        ("AIza", 16, "[REDACTED_API_KEY]"),
        ("AKIA", 14, "[REDACTED_AWS_KEY]"),
        ("ASIA", 14, "[REDACTED_AWS_KEY]"),
        ("xoxb-", 10, "[REDACTED_TOKEN]"),
        ("xoxp-", 10, "[REDACTED_TOKEN]"),
        ("xoxa-", 10, "[REDACTED_TOKEN]"),
        ("xoxr-", 10, "[REDACTED_TOKEN]"),
        ("xoxs-", 10, "[REDACTED_TOKEN]"),
    ];

    for (prefix, min_tail, replacement) in prefixes {
        let mut cursor = 0usize;
        let mut next = String::with_capacity(out.len());
        let mut changed = false;
        while let Some(pos) = out[cursor..].find(prefix) {
            let start = cursor + pos;
            let tail_start = start + prefix.len();
            let boundary_ok = is_token_word_boundary(&out, start);
            let tail_bytes: usize = out[tail_start..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .map(char::len_utf8)
                .sum();
            if boundary_ok && tail_bytes >= min_tail {
                next.push_str(&out[cursor..start]);
                next.push_str(replacement);
                cursor = tail_start + tail_bytes;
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

    // Scrub JWTs (eyJ...header.payload.signature)
    {
        let mut cursor = 0usize;
        let mut next = String::with_capacity(out.len());
        let mut changed = false;
        while let Some(pos) = out[cursor..].find("eyJ") {
            let start = cursor + pos;
            let boundary_ok = is_token_word_boundary(&out, start);
            let tok_bytes: usize = out[start..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .map(char::len_utf8)
                .sum();
            let candidate = out[start..start + tok_bytes].trim_end_matches('.');
            let parts: Vec<&str> = candidate.split('.').collect();
            if boundary_ok
                && candidate.len() >= 24
                && parts.len() == 3
                && parts[0].len() >= 6
                && parts[1].len() >= 4
                && parts[2].len() >= 4
            {
                next.push_str(&out[cursor..start]);
                next.push_str("[REDACTED_TOKEN]");
                cursor = start + candidate.len();
                redactions += 1;
                changed = true;
            } else {
                next.push_str(&out[cursor..start + 3]);
                cursor = start + 3;
            }
        }
        if changed {
            next.push_str(&out[cursor..]);
            out = next;
        }
    }

    // Scrub Authorization Bearer <long-token>
    {
        let lower = out.to_ascii_lowercase();
        if lower.contains("bearer ") {
            let mut cursor = 0usize;
            let mut next = String::with_capacity(out.len());
            let mut changed = false;
            while let Some(pos) = lower[cursor..].find("bearer ") {
                let start = cursor + pos;
                let tok_start = start + "bearer ".len();
                let boundary_ok = is_token_word_boundary(&out, start);
                let tok_bytes: usize = out[tok_start..]
                    .chars()
                    .take_while(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=')
                    })
                    .map(char::len_utf8)
                    .sum();
                if boundary_ok && tok_bytes >= 20 {
                    next.push_str(&out[cursor..tok_start]);
                    next.push_str("[REDACTED_TOKEN]");
                    cursor = tok_start + tok_bytes;
                    redactions += 1;
                    changed = true;
                } else {
                    next.push_str(&out[cursor..tok_start]);
                    cursor = tok_start;
                }
            }
            if changed {
                next.push_str(&out[cursor..]);
                out = next;
            }
        }
    }

    let pem_marker = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
    let rsa_marker = ["-----BEGIN ", "RSA"].concat();
    let openssh_marker = ["-----BEGIN ", "OPENSSH"].concat();
    let ec_marker = ["-----BEGIN ", "EC "].concat();
    if out.contains(&pem_marker)
        || out.contains(&rsa_marker)
        || out.contains(&openssh_marker)
        || out.contains(&ec_marker)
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

    (out, redactions)
}

pub fn prepare_relay_sync_request(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
) -> WpResult<RelaySyncRequest> {
    let roots = ResolvedClientRoots::default();
    prepare_relay_sync_request_with_roots(conn, data_root, &roots, stale_threshold_days)
}

pub fn prepare_relay_sync_request_with_roots(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    stale_threshold_days: u32,
) -> WpResult<RelaySyncRequest> {
    let since_seq = get_relay_last_seq(conn)?;
    let projects = list_projects(conn, stale_threshold_days, ListProjectsQuery::default())?;
    let sensitive_paths = collect_sensitive_paths(data_root, &projects);

    let projects_snapshot: Vec<RelayProjectSnapshot> = projects
        .into_iter()
        .map(|p| RelayProjectSnapshot {
            id: p.id,
            slug: p.slug,
            name: sanitize_for_relay(&p.name, &sensitive_paths),
            status: p.status,
            next_action: p
                .next_action
                .map(|na| sanitize_for_relay(&na, &sensitive_paths)),
            stalled: p.stalled,
            stale_days: p.stale_days,
            latest_handoff_summary: p
                .latest_handoff_summary
                .map(|s| sanitize_for_relay(&s, &sensitive_paths)),
            updated_at: p.updated_at,
        })
        .collect();

    let mut stmt = conn.prepare(
        "SELECT id, title, body, tags_json, source_device, status, created_at
         FROM ideas
         WHERE relay_seq IS NULL AND local_seq IS NULL
         ORDER BY created_at ASC, rowid ASC
         LIMIT ?1",
    )?;
    let mut local_ideas = Vec::new();
    let rows = stmt.query_map([LOCAL_IDEA_SYNC_BATCH_SIZE as i64], |row| {
        let tags_json: String = row.get(3)?;
        let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        let status_str: String = row.get(5)?;
        let status = IdeaStatus::from_db_str(&status_str).unwrap_or(IdeaStatus::Inbox);
        Ok(RelayIdeaDto {
            id: row.get(0)?,
            seq: 0,
            title: row.get(1)?,
            body: row.get(2)?,
            tags,
            source_device: row.get(4)?,
            status,
            created_at: row.get(6)?,
        })
    })?;
    for item in rows {
        let mut idea = item?;
        idea.title = sanitize_for_relay(&idea.title, &sensitive_paths);
        idea.body = sanitize_for_relay(&idea.body, &sensitive_paths);
        idea.tags = idea
            .tags
            .into_iter()
            .map(|t| sanitize_for_relay(&t, &sensitive_paths))
            .collect();
        local_ideas.push(idea);
    }

    let global_metrics = global_analytics(conn, stale_threshold_days, Some(30))?;
    let workflow_brief = get_workflow_brief(
        conn,
        data_root,
        roots,
        stale_threshold_days,
        GetWorkflowBriefInput {
            project_slug_or_path: None,
            include_experiences: Some(true),
            include_skill_hints: Some(false),
        },
    )
    .ok()
    .map(|b| RelayWorkflowBriefSnapshot {
        health_score: b.health_score,
        wip_summary: sanitize_for_relay(&b.wip_summary, &sensitive_paths),
        dominant_client: b
            .dominant_client
            .map(|c| sanitize_for_relay(&c, &sensitive_paths)),
        dominant_model: b
            .dominant_model
            .map(|m| sanitize_for_relay(&m, &sensitive_paths)),
        daily_focus: b
            .next_steps
            .into_iter()
            .take(3)
            .map(|s| sanitize_for_relay(&s, &sensitive_paths))
            .collect(),
        pinned_experiences: b
            .pinned_experiences
            .into_iter()
            .take(3)
            .map(|s| sanitize_for_relay(&s, &sensitive_paths))
            .collect(),
        generated_at: b.generated_at,
    });

    Ok(RelaySyncRequest {
        since_seq,
        local_ideas,
        projects_snapshot,
        global_metrics,
        workflow_brief,
    })
}

pub fn apply_relay_sync_response(
    conn: &Connection,
    resp: RelaySyncResponse,
    pushed_projects: usize,
) -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
    apply_relay_sync_response_with_pushed(conn, resp, pushed_projects, &[])
}

pub fn apply_relay_sync_response_with_pushed(
    conn: &Connection,
    resp: RelaySyncResponse,
    pushed_projects: usize,
    pushed_idea_ids: &[String],
) -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
    let now = Utc::now().to_rfc3339();
    conn.execute_batch("BEGIN IMMEDIATE;")?;

    let res = (|| -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
        if !pushed_idea_ids.is_empty() {
            let mut mark_stmt = conn.prepare(
                "UPDATE ideas
                 SET local_seq = rowid
                 WHERE id = ?1 AND relay_seq IS NULL AND local_seq IS NULL",
            )?;
            for idea_id in pushed_idea_ids {
                mark_stmt.execute([idea_id])?;
            }
        }

        let mut pulled_ideas = 0usize;
        let mut created_ideas = Vec::new();
        for remote_idea in resp.remote_ideas {
            let (idea, inserted) = upsert_remote_idea_in_tx(conn, remote_idea)?;
            if inserted {
                pulled_ideas += 1;
                created_ideas.push(idea);
            }
        }

        let mut pulled_notes = 0usize;
        for note in resp.remote_notes {
            if insert_remote_note_in_tx(conn, &note, &now)? {
                pulled_notes += 1;
            }
        }

        let current_seq = get_relay_last_seq(conn)?;
        let new_seq = current_seq.max(resp.latest_seq.max(0));
        set_relay_last_seq(conn, new_seq, &now)?;

        Ok((
            RelaySyncResultDto {
                pulled_ideas,
                pulled_notes,
                pushed_projects,
                latest_seq: new_seq,
                synced_at: now.clone(),
            },
            created_ideas,
        ))
    })();

    match res {
        Ok(out) => {
            conn.execute_batch("COMMIT;")?;
            Ok(out)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

fn insert_remote_note_in_tx(
    conn: &Connection,
    note: &RelayNoteDto,
    synced_at: &str,
) -> WpResult<bool> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM remote_notes WHERE id = ?1 OR relay_seq = ?2 LIMIT 1",
            params![note.id, note.seq],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Ok(false);
    }

    let project_id: Option<String> = conn
        .query_row(
            "SELECT id FROM projects WHERE slug = ?1 LIMIT 1",
            [&note.project_slug],
            |row| row.get(0),
        )
        .optional()?;

    conn.execute(
        "INSERT INTO remote_notes (id, relay_seq, project_slug, project_id, content, source_device, created_at, synced_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            note.id,
            note.seq,
            note.project_slug,
            project_id,
            note.content,
            note.source_device,
            note.created_at,
            synced_at,
        ],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{sanitize_for_relay, sanitize_for_relay_counted};

    #[test]
    fn sanitize_for_relay_scrubs_windows_unix_chinese_paths_and_tokens() {
        let gh_tok = ["ghp", "_abc1234567890", "XYZ0987654321"].concat();
        let sk_tok = ["sk", "-proj-1234567890", "abcdefghijklmn"].concat();
        let aws_tok = ["AK", "IAIOSFODNN7", "EXAMPLE99"].concat();
        let jwt_tok = [
            "ey",
            "JhbGciOiJIUzI1NiJ9.",
            "eyJzdWIiOiIxMjM0NTYifQ.",
            "sig_9876543210",
        ]
        .concat();
        let pem_line = ["-----BEGIN ", "RSA PRIVATE KEY-----"].concat();

        let input = format!(
            "Check C:\\Users\\alice\\repo\\main.rs and D:\\机密项目\\代码\\lib.rs and C:/work/app.ts, \
             also /Users/bob/.ssh/config and /home/开发者/proj/notes.md! \
             Tokens: {gh_tok} {sk_tok} {aws_tok} {jwt_tok}\n{pem_line}\n\
             Safe URL: https://example.com/home/docs and benign id task-1234567890abcdefghijklmn"
        );

        let (sanitized, count) = sanitize_for_relay_counted(&input, &[]);
        assert!(
            count >= 9,
            "expected >= 9 redactions, got {count}: {sanitized}"
        );
        assert!(!sanitized.contains("C:\\Users\\alice"));
        assert!(!sanitized.contains("D:\\机密项目"));
        assert!(!sanitized.contains("C:/work/app.ts"));
        assert!(!sanitized.contains("/Users/bob"));
        assert!(!sanitized.contains("/home/开发者"));
        assert!(!sanitized.contains(&gh_tok));
        assert!(!sanitized.contains(&sk_tok));
        assert!(!sanitized.contains(&aws_tok));
        assert!(!sanitized.contains(&jwt_tok));
        assert!(!sanitized.contains(&pem_line));

        // Benign URLs and word-embedded 'sk-' (e.g., task-...) MUST NOT be mangled!
        assert!(sanitized.contains("https://example.com/home/docs"));
        assert!(sanitized.contains("task-1234567890abcdefghijklmn"));
        assert!(sanitized.contains("[local-path]"));
        assert!(sanitized.contains("[REDACTED_GH_TOKEN]"));
        assert!(sanitized.contains("[REDACTED_API_KEY]"));
        assert!(sanitized.contains("[REDACTED_AWS_KEY]"));
        assert!(sanitized.contains("[REDACTED_TOKEN]"));
        assert!(sanitized.contains("[REDACTED_PRIVATE_KEY]"));

        // Wrapper returns identical string
        assert_eq!(sanitize_for_relay(&input, &[]), sanitized);
    }
}
