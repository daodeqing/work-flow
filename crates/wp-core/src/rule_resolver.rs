use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use rusqlite::Connection;
use serde_json::Value;
use walkdir::WalkDir;

use crate::config::ResolvedClientRoots;
use crate::dto::intelligence::{
    EffectiveRuleConflictDto, EffectiveRuleSourceDto, ResolveEffectiveRulesRequest,
    ResolveEffectiveRulesResponse,
};
use crate::error::{WpError, WpResult};
use crate::projects::{normalize_path_key, path_starts_with_boundary, resolve_project};
use crate::sessions::{
    extract_rollout_content_parts, read_bounded_line, split_injected_instructions,
};

const MAX_RULE_READ_BYTES: usize = 256 * 1024;
const MAX_PREVIEW_CHARS: usize = 400;
const CODEX_PROBE_LINE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
struct FrontmatterMeta {
    globs: Vec<String>,
    always_apply: Option<bool>,
    trigger: Option<String>,
    body_start_line: usize,
    line_count: usize,
}

fn read_text_capped(path: &Path) -> Option<(String, usize)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let byte_size = meta.len() as usize;
    let file = File::open(path).ok()?;
    let mut raw = Vec::with_capacity(byte_size.min(MAX_RULE_READ_BYTES));
    file.take(MAX_RULE_READ_BYTES as u64)
        .read_to_end(&mut raw)
        .ok()?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    Some((text, byte_size))
}

fn parse_frontmatter(text: &str) -> FrontmatterMeta {
    let lines: Vec<&str> = text.lines().collect();
    let total_lines = lines.len().max(1);
    if lines.first().map(|l| l.trim()) != Some("---") {
        return FrontmatterMeta {
            globs: Vec::new(),
            always_apply: None,
            trigger: None,
            body_start_line: 1,
            line_count: total_lines,
        };
    }

    let mut end_idx = None;
    for (idx, line) in lines.iter().enumerate().skip(1) {
        if line.trim() == "---" {
            end_idx = Some(idx);
            break;
        }
    }
    let Some(fm_end) = end_idx else {
        return FrontmatterMeta {
            globs: Vec::new(),
            always_apply: None,
            trigger: None,
            body_start_line: 1,
            line_count: total_lines,
        };
    };

    let mut meta = FrontmatterMeta {
        globs: Vec::new(),
        always_apply: None,
        trigger: None,
        body_start_line: (fm_end + 2).min(total_lines),
        line_count: total_lines,
    };

    let mut in_list_key: Option<&'static str> = None;
    for line in &lines[1..fm_end] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if in_list_key == Some("globs") {
                let val = item.trim().trim_matches(['"', '\'']).trim();
                if !val.is_empty() {
                    meta.globs.push(val.to_string());
                }
            }
            continue;
        }
        in_list_key = None;
        if let Some((raw_k, raw_v)) = trimmed.split_once(':') {
            let key = raw_k.trim().to_ascii_lowercase();
            let val = raw_v.trim();
            match key.as_str() {
                "globs" | "paths" => {
                    if val.is_empty() {
                        in_list_key = Some("globs");
                    } else if val.starts_with('[') && val.ends_with(']') {
                        let inner = &val[1..val.len() - 1];
                        for part in inner.split(',') {
                            let clean = part.trim().trim_matches(['"', '\'']).trim();
                            if !clean.is_empty() {
                                meta.globs.push(clean.to_string());
                            }
                        }
                    } else {
                        for part in val.split(',') {
                            let clean = part.trim().trim_matches(['"', '\'']).trim();
                            if !clean.is_empty() {
                                meta.globs.push(clean.to_string());
                            }
                        }
                    }
                }
                "alwaysapply" | "always_apply" => {
                    let clean = val.trim_matches(['"', '\'']).to_ascii_lowercase();
                    if clean == "true" {
                        meta.always_apply = Some(true);
                    } else if clean == "false" {
                        meta.always_apply = Some(false);
                    }
                }
                "trigger" => {
                    let clean = val.trim_matches(['"', '\'']).trim();
                    if !clean.is_empty() {
                        meta.trigger = Some(clean.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    meta
}

fn sanitize_sub_path(raw: Option<&str>) -> WpResult<String> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(String::new());
    };
    let slash_norm = s.replace('\\', "/");
    let stripped = slash_norm.trim_start_matches("./").trim_matches('/');
    if stripped.is_empty() || stripped == "." {
        return Ok(String::new());
    }
    for comp in Path::new(stripped).components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(WpError::PathSafety(format!(
                    "sub_path '{s}' cannot contain parent traversal or root components"
                )));
            }
        }
    }
    Ok(stripped.to_string())
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p_norm = pattern.trim().replace('\\', "/");
    let p_clean = p_norm.trim_start_matches("./").trim_start_matches('/');
    let t_clean = text.trim().replace('\\', "/");
    let p: Vec<char> = p_clean.chars().collect();
    let t: Vec<char> = t_clean.chars().collect();
    glob_match_chars(&p, &t)
}

fn glob_match_chars(p: &[char], t: &[char]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    let mut star_is_double = false;

    while ti < t.len() {
        if pi + 1 < p.len() && p[pi] == '*' && p[pi + 1] == '*' {
            let mut next_pi = pi + 2;
            while next_pi < p.len() && (p[next_pi] == '*' || p[next_pi] == '/') {
                if p[next_pi] == '/' {
                    next_pi += 1;
                    break;
                }
                next_pi += 1;
            }
            if glob_match_chars(&p[next_pi..], &t[ti..]) {
                return true;
            }
            star_pi = Some(next_pi);
            star_ti = ti;
            star_is_double = true;
            pi = next_pi;
            continue;
        }
        if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi + 1);
            star_ti = ti;
            star_is_double = false;
            pi += 1;
            continue;
        }
        if pi < p.len() && (p[pi] == '?' && t[ti] != '/' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
            continue;
        }
        if let Some(sp) = star_pi {
            if !star_is_double && t[star_ti] == '/' {
                return false;
            }
            star_ti += 1;
            ti = star_ti;
            pi = sp;
            continue;
        }
        return false;
    }

    while pi < p.len() && (p[pi] == '*' || (p[pi] == '/' && pi > 0 && p[pi - 1] == '*')) {
        pi += 1;
    }
    pi == p.len()
}

fn detect_workspace_subdirs(workspace: &Path) -> Vec<String> {
    let mut out = BTreeSet::new();
    let ignore = [
        ".git",
        "node_modules",
        "target",
        "dist",
        "build",
        ".venv",
        "venv",
        "__pycache__",
        ".next",
    ];
    let markers = [
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
        "requirements.txt",
        "go.mod",
        "AGENTS.md",
        "AGENTS.override.md",
        "CLAUDE.md",
        "GEMINI.md",
        ".cursorrules",
        ".windsurfrules",
        ".clinerules",
    ];

    for entry in WalkDir::new(workspace)
        .min_depth(1)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !ignore.iter().any(|ig| name.eq_ignore_ascii_case(ig))
        })
        .flatten()
    {
        if !entry.file_type().is_dir() {
            continue;
        }
        let p = entry.path();
        let has_marker = markers.iter().any(|m| p.join(m).exists())
            || p.join(".cursor").join("rules").is_dir()
            || p.join(".claude").join("rules").is_dir()
            || p.join(".windsurf").join("rules").is_dir()
            || p.join(".augment").join("rules").is_dir()
            || p.join(".agent").join("rules").is_dir();
        if has_marker {
            if let Ok(rel) = p.strip_prefix(workspace) {
                let s = rel.to_string_lossy().replace('\\', "/");
                if !s.is_empty() {
                    out.insert(s);
                }
            }
        }
        if out.len() >= 24 {
            break;
        }
    }

    out.into_iter().collect()
}

fn collect_probe_targets(workspace: &Path, sub_path: &str) -> Vec<String> {
    if sub_path.is_empty() {
        return vec![String::new()];
    }
    let mut targets = vec![sub_path.to_string()];
    let joined = workspace.join(sub_path);
    if joined.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&joined) {
            let mut count = 0usize;
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_file() {
                    if let Ok(rel) = p.strip_prefix(workspace) {
                        targets.push(rel.to_string_lossy().replace('\\', "/"));
                        count += 1;
                        if count >= 40 {
                            break;
                        }
                    }
                }
            }
        }
        // Fallback probe so directory rules also test sub_path/*
        targets.push(format!("{sub_path}/_probe"));
    }
    targets
}

fn eval_globs_for_targets(globs: &[String], targets: &[String], sub_path: &str) -> (bool, String) {
    if globs.is_empty() {
        return (true, "无 glob 限制（目录默认生效）".to_string());
    }
    for g in globs {
        for t in targets {
            if !t.is_empty() && glob_match(g, t) {
                return (true, format!("命中路径规则 `{g}`"));
            }
        }
        if !sub_path.is_empty()
            && (glob_match(g, &format!("{sub_path}/index")) || g.starts_with(sub_path))
        {
            return (true, format!("命中目录前缀 `{g}`"));
        }
    }
    (
        false,
        format!("未命中当前目录/文件（限定 `{}`）", globs.join(", ")),
    )
}

fn collect_hierarchy_dirs(workspace: &Path, active_sub_path: &str) -> Vec<(PathBuf, String)> {
    let mut dirs = vec![(workspace.to_path_buf(), String::new())];
    if active_sub_path.is_empty() {
        return dirs;
    }
    let sub_full = workspace.join(active_sub_path);
    let rel_dir = if sub_full.is_file() {
        Path::new(active_sub_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default()
    } else {
        active_sub_path.to_string()
    };
    let mut cur = workspace.to_path_buf();
    let mut rel_acc = String::new();
    for seg in rel_dir.split('/').filter(|s| !s.is_empty()) {
        cur = cur.join(seg);
        if !rel_acc.is_empty() {
            rel_acc.push('/');
        }
        rel_acc.push_str(seg);
        if cur.is_dir() {
            dirs.push((cur.clone(), rel_acc.clone()));
        }
    }
    dirs
}

fn make_preview(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= MAX_PREVIEW_CHARS {
        trimmed.to_string()
    } else {
        let head: String = trimmed.chars().take(MAX_PREVIEW_CHARS).collect();
        format!("{head}…")
    }
}

fn normalize_client(raw: &str) -> WpResult<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "codex" | "chatgpt" => "codex",
        "claude" | "claude_code" | "claudecode" => "claude",
        "antigravity" | "gemini" => "antigravity",
        "cursor" => "cursor",
        "windsurf" => "windsurf",
        "cline" => "cline",
        "augment" | "augment_code" | "augmentcode" => "augment",
        _ => {
            return Err(WpError::Validation(format!(
                "unsupported rule resolver client '{raw}'"
            )));
        }
    };
    Ok(canonical.to_string())
}

fn check_codex_rollout_proof(
    conn: &Connection,
    workspace_path: &Path,
    matched_rules: &[EffectiveRuleSourceDto],
) -> Option<String> {
    if matched_rules.is_empty() {
        return None;
    }
    let ws_canon = normalize_path_key(&workspace_path.to_string_lossy());
    if ws_canon.is_empty() {
        return None;
    }
    let mut stmt = conn
        .prepare(
            "SELECT id, external_session_id, workspace_path, source_path
             FROM sessions
             WHERE client = 'codex' AND workspace_path IS NOT NULL AND workspace_path != ''
             ORDER BY COALESCE(session_updated_at, indexed_at) DESC
             LIMIT 30",
        )
        .ok()?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .ok()?;

    for row in rows.flatten() {
        let (_id, ext_id, sess_ws, source_path) = row;
        let sess_canon = normalize_path_key(&sess_ws);
        if sess_canon != ws_canon
            && !path_starts_with_boundary(&sess_canon, &ws_canon)
            && !path_starts_with_boundary(&ws_canon, &sess_canon)
        {
            continue;
        }
        let path = Path::new(&source_path);
        if !path.is_file() {
            continue;
        }
        let Ok(file) = File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        for _ in 0..80 {
            let line = match read_bounded_line(&mut reader, CODEX_PROBE_LINE_BYTES) {
                Ok(crate::sessions::BoundedLine::Line(l)) => l,
                Ok(crate::sessions::BoundedLine::Oversized) => continue,
                _ => break,
            };
            let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            let parts = val
                .get("payload")
                .and_then(|p| p.get("content"))
                .map(extract_rollout_content_parts)
                .unwrap_or_default();
            for part in parts {
                let (blocks, _) = split_injected_instructions(&part);
                if blocks.iter().any(|b| b.kind == "agents_instructions") {
                    return Some(ext_id);
                }
            }
        }
    }
    None
}

pub fn resolve_effective_rules(
    conn: &Connection,
    roots: &ResolvedClientRoots,
    req: ResolveEffectiveRulesRequest,
) -> WpResult<ResolveEffectiveRulesResponse> {
    let client = normalize_client(&req.client)?;
    let sub_path = sanitize_sub_path(req.sub_path.as_deref())?;

    let resolved_ws_str = if let Some(pid) = req
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let proj = resolve_project(conn, 7, pid)?;
        proj.local_path
    } else {
        req.workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let ws_path_buf = resolved_ws_str
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let detected_subdirs = ws_path_buf
        .as_deref()
        .map(detect_workspace_subdirs)
        .unwrap_or_default();
    let probe_targets = ws_path_buf
        .as_deref()
        .map(|w| collect_probe_targets(w, &sub_path))
        .unwrap_or_default();

    let mut rules: Vec<EffectiveRuleSourceDto> = Vec::new();
    let mut push_file = |path: &Path,
                         rel_path: String,
                         scope: &str,
                         legacy: bool,
                         eval_globs: bool,
                         default_reason: &str| {
        if let Some((content, byte_size)) = read_text_capped(path) {
            let fm = parse_frontmatter(&content);
            let (matched, match_reason) = if legacy {
                (
                    true,
                    "遗留路径 `.agents/rules`（建议迁移到 `.agent/rules`）".to_string(),
                )
            } else if fm.always_apply == Some(true) || fm.trigger.as_deref() == Some("always_on") {
                (true, "alwaysApply / always_on 全域生效".to_string())
            } else if eval_globs && !fm.globs.is_empty() {
                eval_globs_for_targets(&fm.globs, &probe_targets, &sub_path)
            } else if fm.trigger.as_deref() == Some("manual") {
                (false, "manual 手动触发，未显式引用".to_string())
            } else {
                (true, default_reason.to_string())
            };

            rules.push(EffectiveRuleSourceDto {
                source_path: path.to_string_lossy().replace('\\', "/"),
                rel_path,
                scope: scope.to_string(),
                line_start: fm.body_start_line,
                line_end: fm.line_count,
                byte_size,
                matched,
                match_reason,
                always_apply: fm.always_apply,
                globs: fm.globs,
                trigger: fm.trigger,
                duplicate_of: None,
                legacy,
                preview: make_preview(&content),
            });
        }
    };

    // 1. Global user rules
    match client.as_str() {
        "codex" => {
            if let Some(ref home) = roots.codex_home {
                push_file(
                    &home.join("AGENTS.override.md"),
                    "~/.codex/AGENTS.override.md".to_string(),
                    "global",
                    false,
                    false,
                    "Codex 全局覆盖规则",
                );
                push_file(
                    &home.join("AGENTS.md"),
                    "~/.codex/AGENTS.md".to_string(),
                    "global",
                    false,
                    false,
                    "Codex 全局默认规则",
                );
            }
        }
        "claude" => {
            if let Some(ref home) = roots.claude_home {
                push_file(
                    &home.join("CLAUDE.md"),
                    "~/.claude/CLAUDE.md".to_string(),
                    "global",
                    false,
                    false,
                    "Claude Code 全局规则",
                );
            }
        }
        "antigravity" => {
            if let Some(ref home) = roots.gemini_root {
                push_file(
                    &home.join("GEMINI.md"),
                    "~/.gemini/GEMINI.md".to_string(),
                    "global",
                    false,
                    false,
                    "Antigravity 全局规则",
                );
            }
        }
        _ => {}
    }

    // 2. Workspace hierarchy & client-specific rule files
    if let Some(ref ws) = ws_path_buf {
        let hierarchy = collect_hierarchy_dirs(ws, &sub_path);
        match client.as_str() {
            "codex" => {
                for (dir, rel_dir) in &hierarchy {
                    let prefix = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        format!("{rel_dir}/")
                    };
                    let scope = if rel_dir.is_empty() {
                        "workspace_root"
                    } else {
                        "subdir"
                    };
                    push_file(
                        &dir.join("AGENTS.override.md"),
                        format!("{prefix}AGENTS.override.md"),
                        scope,
                        false,
                        false,
                        "Codex 目录覆盖文件",
                    );
                    push_file(
                        &dir.join("AGENTS.md"),
                        format!("{prefix}AGENTS.md"),
                        scope,
                        false,
                        false,
                        "Codex 目录继承链生效",
                    );
                }
            }
            "claude" => {
                for (dir, rel_dir) in &hierarchy {
                    let prefix = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        format!("{rel_dir}/")
                    };
                    let scope = if rel_dir.is_empty() {
                        "workspace_root"
                    } else {
                        "subdir"
                    };
                    push_file(
                        &dir.join("CLAUDE.md"),
                        format!("{prefix}CLAUDE.md"),
                        scope,
                        false,
                        false,
                        "Claude Code 目录继承链生效",
                    );
                    push_file(
                        &dir.join("CLAUDE.local.md"),
                        format!("{prefix}CLAUDE.local.md"),
                        scope,
                        false,
                        false,
                        "Claude Code 本地规则文件",
                    );
                    let rules_dir = dir.join(".claude").join("rules");
                    if let Ok(rd) = std::fs::read_dir(&rules_dir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                push_file(
                                    &p,
                                    format!("{prefix}.claude/rules/{name}"),
                                    "rule_dir",
                                    false,
                                    true,
                                    "Claude Code .claude/rules 目录规则",
                                );
                            }
                        }
                    }
                }
            }
            "antigravity" => {
                push_file(
                    &ws.join("GEMINI.md"),
                    "GEMINI.md".to_string(),
                    "workspace_root",
                    false,
                    false,
                    "Antigravity 项目根规则",
                );
                for (sub, legacy) in [(".agent", false), (".agents", true)] {
                    let rdir = ws.join(sub).join("rules");
                    if let Ok(rd) = std::fs::read_dir(&rdir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                push_file(
                                    &p,
                                    format!("{sub}/rules/{name}"),
                                    "rule_dir",
                                    legacy,
                                    true,
                                    "Antigravity 工作区规则",
                                );
                            }
                        }
                    }
                }
            }
            "cursor" => {
                push_file(
                    &ws.join(".cursorrules"),
                    ".cursorrules".to_string(),
                    "workspace_root",
                    true,
                    false,
                    "Cursor 遗留 .cursorrules 文件",
                );
                for (dir, rel_dir) in &hierarchy {
                    let prefix = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        format!("{rel_dir}/")
                    };
                    let rdir = dir.join(".cursor").join("rules");
                    if let Ok(rd) = std::fs::read_dir(&rdir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                            if ext == "mdc" || ext == "md" {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                push_file(
                                    &p,
                                    format!("{prefix}.cursor/rules/{name}"),
                                    "rule_dir",
                                    false,
                                    true,
                                    "Cursor 目录规则（无 globs 限制）",
                                );
                            }
                        }
                    }
                }
            }
            "windsurf" => {
                push_file(
                    &ws.join(".windsurfrules"),
                    ".windsurfrules".to_string(),
                    "workspace_root",
                    true,
                    false,
                    "Windsurf 遗留 .windsurfrules 文件",
                );
                for (dir, rel_dir) in &hierarchy {
                    let prefix = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        format!("{rel_dir}/")
                    };
                    let rdir = dir.join(".windsurf").join("rules");
                    if let Ok(rd) = std::fs::read_dir(&rdir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                push_file(
                                    &p,
                                    format!("{prefix}.windsurf/rules/{name}"),
                                    "rule_dir",
                                    false,
                                    true,
                                    "Windsurf 目录规则",
                                );
                            }
                        }
                    }
                }
            }
            "cline" => {
                let cr = ws.join(".clinerules");
                if cr.is_file() {
                    push_file(
                        &cr,
                        ".clinerules".to_string(),
                        "workspace_root",
                        false,
                        false,
                        "Cline 单文件规则",
                    );
                } else if cr.is_dir() {
                    if let Ok(rd) = std::fs::read_dir(&cr) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                push_file(
                                    &p,
                                    format!(".clinerules/{name}"),
                                    "rule_dir",
                                    false,
                                    true,
                                    "Cline .clinerules 目录规则",
                                );
                            }
                        }
                    }
                }
            }
            "augment" => {
                push_file(
                    &ws.join(".augment-guidelines"),
                    ".augment-guidelines".to_string(),
                    "workspace_root",
                    false,
                    false,
                    "Augment 根目录规范文件",
                );
                for (dir, rel_dir) in &hierarchy {
                    let prefix = if rel_dir.is_empty() {
                        String::new()
                    } else {
                        format!("{rel_dir}/")
                    };
                    let rdir = dir.join(".augment").join("rules");
                    if let Ok(rd) = std::fs::read_dir(&rdir) {
                        for entry in rd.flatten() {
                            let p = entry.path();
                            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                push_file(
                                    &p,
                                    format!("{prefix}.augment/rules/{name}"),
                                    "rule_dir",
                                    false,
                                    true,
                                    "Augment .augment/rules 规则",
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // 3. Duplicate content / legacy dual-dir conflict detection
    let mut conflicts: Vec<EffectiveRuleConflictDto> = Vec::new();
    let mut seen_bodies: HashMap<String, String> = HashMap::new();
    for rule in &mut rules {
        let norm_body: String = rule
            .preview
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        if norm_body.len() >= 40 {
            if let Some(first_path) = seen_bodies.get(&norm_body) {
                if first_path != &rule.rel_path {
                    rule.duplicate_of = Some(first_path.clone());
                    conflicts.push(EffectiveRuleConflictDto {
                        kind: "duplicate".to_string(),
                        message: format!("规则内容与 `{first_path}` 重复"),
                        paths: vec![first_path.clone(), rule.rel_path.clone()],
                    });
                }
            } else {
                seen_bodies.insert(norm_body, rule.rel_path.clone());
            }
        }
        if rule.legacy {
            conflicts.push(EffectiveRuleConflictDto {
                kind: "legacy_path".to_string(),
                message: format!("发现遗留规则路径 `{}`，建议统一迁移", rule.rel_path),
                paths: vec![rule.rel_path.clone()],
            });
        }
    }

    // 4. Honest load status (ONLY Codex rollout # AGENTS.md instructions counts as confirmed_loaded!)
    let matched_rules: Vec<EffectiveRuleSourceDto> =
        rules.iter().filter(|r| r.matched).cloned().collect();
    let verified_session_id = if client == "codex" {
        ws_path_buf
            .as_deref()
            .and_then(|ws| check_codex_rollout_proof(conn, ws, &matched_rules))
    } else {
        None
    };
    let (load_status, load_status_detail) = if let Some(ref sid) = verified_session_id {
        (
            "confirmed_loaded".to_string(),
            format!("已在 Codex 最近会话（{sid}）的 AGENTS.md 注入记录中实测确认加载"),
        )
    } else {
        (
            "simulated_match".to_string(),
            "按客户端规则路径与 glob 静态推演匹配；未读取到该客户端的实测加载回执".to_string(),
        )
    };

    let matched_count = rules.iter().filter(|r| r.matched).count();

    Ok(ResolveEffectiveRulesResponse {
        client,
        workspace_path: ws_path_buf.map(|p| p.to_string_lossy().replace('\\', "/")),
        active_sub_path: sub_path,
        detected_subdirs,
        load_status,
        load_status_detail,
        verified_session_id,
        matched_count,
        rules,
        conflicts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use tempfile::TempDir;

    #[test]
    fn monorepo_subdir_matching_and_honest_load_status() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();
        let ws = tmp.path().join("monorepo");
        let py_dir = ws.join("services").join("py-worker");
        let go_dir = ws.join("services").join("go-api");
        let wind_rules = ws.join(".windsurf").join("rules");
        std::fs::create_dir_all(&py_dir).unwrap();
        std::fs::create_dir_all(&go_dir).unwrap();
        std::fs::create_dir_all(&wind_rules).unwrap();

        std::fs::write(py_dir.join("pyproject.toml"), "[project]\nname = \"w\"\n").unwrap();
        std::fs::write(py_dir.join("app.py"), "print(1)\n").unwrap();
        std::fs::write(go_dir.join("go.mod"), "module example.com/api\n").unwrap();
        std::fs::write(go_dir.join("main.go"), "package main\n").unwrap();

        std::fs::write(
            wind_rules.join("python.md"),
            "---\ntrigger: glob\nglobs:\n  - \"**/*.py\"\n---\nUse type hints everywhere.\n",
        )
        .unwrap();
        std::fs::write(
            wind_rules.join("go.md"),
            "---\ntrigger: glob\nglobs:\n  - \"services/go-api/**\"\n  - \"**/*.go\"\n---\nRun go vet before finishing.\n",
        )
        .unwrap();

        let res_go = resolve_effective_rules(
            &conn,
            &ResolvedClientRoots::default(),
            ResolveEffectiveRulesRequest {
                client: "windsurf".to_string(),
                project_id: None,
                workspace_path: Some(ws.to_string_lossy().into_owned()),
                sub_path: Some("services/go-api".to_string()),
            },
        )
        .unwrap();

        assert_eq!(res_go.load_status, "simulated_match");
        assert!(res_go.verified_session_id.is_none());
        assert!(res_go
            .detected_subdirs
            .contains(&"services/go-api".to_string()));
        assert!(res_go
            .detected_subdirs
            .contains(&"services/py-worker".to_string()));

        let go_rule = res_go
            .rules
            .iter()
            .find(|r| r.rel_path.ends_with("go.md"))
            .unwrap();
        let py_rule = res_go
            .rules
            .iter()
            .find(|r| r.rel_path.ends_with("python.md"))
            .unwrap();
        assert!(go_rule.matched);
        assert!(!py_rule.matched);
    }

    #[test]
    fn rejects_subpath_traversal() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();
        let err = resolve_effective_rules(
            &conn,
            &ResolvedClientRoots::default(),
            ResolveEffectiveRulesRequest {
                client: "codex".to_string(),
                project_id: None,
                workspace_path: Some(tmp.path().to_string_lossy().into_owned()),
                sub_path: Some("../../etc/passwd".to_string()),
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("traversal") || err.to_string().contains("sub_path"));
    }

    #[test]
    fn codex_confirmed_loaded_only_when_rollout_proves_injection() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();
        let ws = tmp.path().join("codex-repo");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("AGENTS.md"), "# Rules\nAlways test.\n").unwrap();

        // Without rollout evidence -> simulated_match
        let res1 = resolve_effective_rules(
            &conn,
            &ResolvedClientRoots::default(),
            ResolveEffectiveRulesRequest {
                client: "codex".to_string(),
                project_id: None,
                workspace_path: Some(ws.to_string_lossy().into_owned()),
                sub_path: None,
            },
        )
        .unwrap();
        assert_eq!(res1.load_status, "simulated_match");

        // With Codex rollout JSONL proving AGENTS.md instructions -> confirmed_loaded
        let rollout_path = tmp.path().join("rollout-test.jsonl");
        let rollout_line = serde_json::json!({
            "timestamp": "2026-12-01T10:00:00Z",
            "type": "response_item",
            "payload": {
                "role": "user",
                "content": [{
                    "type": "input_text",
                    "text": "# AGENTS.md instructions for codex-repo\n\n<INSTRUCTIONS>\n# Rules\nAlways test.\n</INSTRUCTIONS>"
                }]
            }
        });
        std::fs::write(&rollout_path, format!("{rollout_line}\n")).unwrap();
        conn.execute(
            "INSERT INTO sessions (
                id, client, external_session_id, title, preview, workspace_path,
                source_path, source_mtime, source_size, source_sha256, message_count, parser_version, indexed_at
             ) VALUES ('s1', 'codex', 'ext-123', 'Session', 'hi', ?1, ?2, 100, 100, 'sha-test', 1, 4, '2026-12-01T10:00:00Z')",
            [
                ws.to_string_lossy().as_ref(),
                rollout_path.to_string_lossy().as_ref(),
            ],
        )
        .unwrap();

        let res2 = resolve_effective_rules(
            &conn,
            &ResolvedClientRoots::default(),
            ResolveEffectiveRulesRequest {
                client: "codex".to_string(),
                project_id: None,
                workspace_path: Some(ws.to_string_lossy().into_owned()),
                sub_path: None,
            },
        )
        .unwrap();
        assert_eq!(res2.load_status, "confirmed_loaded");
        assert_eq!(res2.verified_session_id.as_deref(), Some("ext-123"));
    }
}
