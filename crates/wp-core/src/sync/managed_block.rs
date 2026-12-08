use std::path::Path;

use crate::error::{WpError, WpResult};

pub const ANTIGRAVITY_MAX_RULE_BYTES: usize = 24_000;
pub const XDT_MANAGED_FILENAME: &str = "AGENTS.md.xdt-managed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ManagedScope {
    GlobalRules,
    ProjectHandoff,
    WorkflowRules,
}

impl ManagedScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GlobalRules => "global_rules",
            Self::ProjectHandoff => "project_handoff",
            Self::WorkflowRules => "workflow_rules",
        }
    }

    pub fn from_attr(s: &str) -> Option<Self> {
        match s {
            "global_rules" => Some(Self::GlobalRules),
            "project_handoff" => Some(Self::ProjectHandoff),
            "workflow_rules" => Some(Self::WorkflowRules),
            _ => None,
        }
    }
}

pub fn is_xdt_managed_marker_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(XDT_MANAGED_FILENAME))
}

pub fn is_antigravity_rule_path(path: &Path) -> bool {
    let is_gemini = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("GEMINI.md"));
    if is_gemini {
        return true;
    }
    let is_md = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if !is_md {
        return false;
    }
    let comps: Vec<String> = path
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(|s| s.to_ascii_lowercase()))
        .collect();
    comps
        .windows(2)
        .any(|w| (w[0] == ".agent" || w[0] == ".agents") && w[1] == "rules")
}

pub fn enforce_antigravity_cap(path: &Path, content: &str) -> WpResult<()> {
    if is_antigravity_rule_path(path) && content.len() > ANTIGRAVITY_MAX_RULE_BYTES {
        return Err(WpError::Validation(format!(
            "Antigravity rule file '{}' exceeds {ANTIGRAVITY_MAX_RULE_BYTES}-byte limit ({} bytes)",
            path.display(),
            content.len()
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct BlockSpan {
    scope: ManagedScope,
    start_line: usize,
    end_line: usize,
}

fn split_lines_exact(s: &str) -> (Vec<&str>, bool) {
    if s.is_empty() {
        return (Vec::new(), false);
    }
    let had_trailing = s.ends_with('\n');
    let trimmed = if let Some(t) = s.strip_suffix("\r\n") {
        t
    } else if let Some(t) = s.strip_suffix('\n') {
        t
    } else {
        s
    };
    let lines = trimmed
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    (lines, had_trailing)
}

fn parse_start_marker(trimmed_line: &str) -> WpResult<Option<ManagedScope>> {
    if !trimmed_line.starts_with("<!-- WORK_PLATFORM:MANAGED:START") {
        return Ok(None);
    }
    if !trimmed_line.ends_with("-->") {
        return Err(WpError::Integrity(format!(
            "malformed managed START marker (missing closing '-->'): {trimmed_line}"
        )));
    }
    let Some(scope_pos) = trimmed_line.find("scope=\"") else {
        return Err(WpError::Integrity(format!(
            "malformed managed START marker (missing scope attribute): {trimmed_line}"
        )));
    };
    let after_quote = &trimmed_line[scope_pos + "scope=\"".len()..];
    let Some(end_quote) = after_quote.find('"') else {
        return Err(WpError::Integrity(format!(
            "malformed managed START marker (unclosed scope quote): {trimmed_line}"
        )));
    };
    let scope_str = &after_quote[..end_quote];
    let scope = ManagedScope::from_attr(scope_str).ok_or_else(|| {
        WpError::Integrity(format!(
            "unknown managed block scope '{scope_str}' in marker: {trimmed_line}"
        ))
    })?;
    Ok(Some(scope))
}

fn is_end_marker(trimmed_line: &str) -> WpResult<bool> {
    if !trimmed_line.starts_with("<!-- WORK_PLATFORM:MANAGED:END") {
        return Ok(false);
    }
    if trimmed_line != "<!-- WORK_PLATFORM:MANAGED:END -->" {
        return Err(WpError::Integrity(format!(
            "malformed managed END marker: {trimmed_line}"
        )));
    }
    Ok(true)
}

pub fn validate_no_managed_markers(text: &str, context: &str) -> WpResult<()> {
    for (idx, line) in text.lines().enumerate() {
        if line.contains("WORK_PLATFORM:MANAGED:") {
            return Err(WpError::Validation(format!(
                "{context} cannot contain reserved 'WORK_PLATFORM:MANAGED:' marker at line {}",
                idx + 1
            )));
        }
    }
    Ok(())
}

pub fn upsert_managed_block(
    existing: &str,
    scope: ManagedScope,
    managed_body: &str,
) -> WpResult<String> {
    validate_no_managed_markers(managed_body, "managed block content")?;
    let (has_bom, content) = match existing.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, existing),
    };
    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (lines, had_trailing) = split_lines_exact(content);

    let mut open_block: Option<(ManagedScope, usize)> = None;
    let mut blocks: Vec<BlockSpan> = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if let Some(parsed_scope) = parse_start_marker(trimmed)? {
            if open_block.is_some() {
                return Err(WpError::Integrity(format!(
                    "nested WORK_PLATFORM:MANAGED:START marker at line {}",
                    idx + 1
                )));
            }
            open_block = Some((parsed_scope, idx));
            continue;
        }
        if is_end_marker(trimmed)? {
            let Some((start_scope, start_idx)) = open_block.take() else {
                return Err(WpError::Integrity(format!(
                    "orphan WORK_PLATFORM:MANAGED:END marker without matching START at line {}",
                    idx + 1
                )));
            };
            if blocks.iter().any(|b| b.scope == start_scope) {
                return Err(WpError::Integrity(format!(
                    "duplicate managed block for scope '{}' at line {}",
                    start_scope.as_str(),
                    start_idx + 1
                )));
            }
            blocks.push(BlockSpan {
                scope: start_scope,
                start_line: start_idx,
                end_line: idx,
            });
            continue;
        }
        if trimmed.contains("WORK_PLATFORM:MANAGED:") {
            return Err(WpError::Integrity(format!(
                "corrupted managed marker syntax at line {}: {trimmed}",
                idx + 1
            )));
        }
    }

    if let Some((unclosed_scope, start_idx)) = open_block {
        return Err(WpError::Integrity(format!(
            "unclosed WORK_PLATFORM:MANAGED:START for scope '{}' at line {}",
            unclosed_scope.as_str(),
            start_idx + 1
        )));
    }

    let body_trimmed = managed_body.trim_matches(['\r', '\n']);
    let mut block_lines: Vec<String> = Vec::new();
    block_lines.push(format!(
        "<!-- WORK_PLATFORM:MANAGED:START scope=\"{}\" version=\"1\" -->",
        scope.as_str()
    ));
    if !body_trimmed.is_empty() {
        for bl in body_trimmed.split('\n') {
            block_lines.push(bl.strip_suffix('\r').unwrap_or(bl).to_string());
        }
    }
    block_lines.push("<!-- WORK_PLATFORM:MANAGED:END -->".to_string());

    let mut out_lines: Vec<String> = Vec::new();
    let final_trailing: bool;

    if let Some(target_span) = blocks.into_iter().find(|b| b.scope == scope) {
        for l in &lines[..target_span.start_line] {
            out_lines.push((*l).to_string());
        }
        out_lines.extend(block_lines);
        for l in &lines[target_span.end_line + 1..] {
            out_lines.push((*l).to_string());
        }
        final_trailing = if content.is_empty() {
            true
        } else {
            had_trailing
        };
    } else {
        for l in &lines {
            out_lines.push((*l).to_string());
        }
        if !out_lines.is_empty() {
            if let Some(last) = out_lines.last() {
                if !last.trim().is_empty() {
                    out_lines.push(String::new());
                }
            }
        }
        out_lines.extend(block_lines);
        final_trailing = true;
    }

    let mut joined = if has_bom {
        format!("\u{feff}{}", out_lines.join(eol))
    } else {
        out_lines.join(eol)
    };
    if final_trailing && !out_lines.is_empty() {
        joined.push_str(eol);
    }
    Ok(joined)
}

pub fn remove_managed_block(existing: &str, scope: ManagedScope) -> String {
    let (has_bom, content) = match existing.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, existing),
    };
    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (lines, had_trailing) = split_lines_exact(content);

    let mut open_block: Option<(ManagedScope, usize)> = None;
    let mut blocks: Vec<BlockSpan> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if let Ok(Some(parsed_scope)) = parse_start_marker(trimmed) {
            if open_block.is_none() {
                open_block = Some((parsed_scope, idx));
            }
            continue;
        }
        if matches!(is_end_marker(trimmed), Ok(true)) {
            if let Some((start_scope, start_idx)) = open_block.take() {
                blocks.push(BlockSpan {
                    scope: start_scope,
                    start_line: start_idx,
                    end_line: idx,
                });
            }
        }
    }

    let targets: Vec<BlockSpan> = blocks.into_iter().filter(|b| b.scope == scope).collect();
    if targets.is_empty() {
        return existing.to_string();
    }

    let mut out_lines: Vec<String> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if targets
            .iter()
            .any(|b| idx >= b.start_line && idx <= b.end_line)
        {
            continue;
        }
        out_lines.push((*line).to_string());
    }

    while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
        out_lines.pop();
    }
    while out_lines.first().is_some_and(|l| l.trim().is_empty()) {
        out_lines.remove(0);
    }

    if out_lines.is_empty() {
        return String::new();
    }

    let mut joined = if has_bom {
        format!("\u{feff}{}", out_lines.join(eol))
    } else {
        out_lines.join(eol)
    };
    if had_trailing || !out_lines.is_empty() {
        joined.push_str(eol);
    }
    joined
}
