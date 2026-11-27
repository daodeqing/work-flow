use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{DateTime, Utc};

use crate::db::is_cjk;
use crate::dto::context::{
    ContextBudgetSummary, ContextHealthDto, FileBudgetDto, SlimContextRequest, SlimContextResponse,
};
use crate::error::WpResult;
use crate::workspace::{atomic_write, project_dir};

pub fn estimate_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if is_cjk(ch) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    (cjk * 6 + other).div_ceil(4)
}

pub fn inspect_health(
    data_root: &Path,
    project_id: &str,
    slug: &str,
    handoff_block: Option<&str>,
    budget_threshold_tokens: usize,
) -> WpResult<ContextHealthDto> {
    let dir = project_dir(data_root, slug)?;
    let now = Utc::now();
    let mut files = Vec::new();

    for file_name in ["STATUS.md", "MEMORY.md"] {
        let p = dir.join(file_name);
        if p.exists() {
            let content = std::fs::read_to_string(&p)?;
            let chars = content.chars().count();
            let est_tokens = estimate_tokens(&content);
            let stale_days = compute_file_stale_days(&p, &content, now);
            files.push(FileBudgetDto {
                name: file_name.to_string(),
                chars,
                est_tokens,
                stale_days,
                exists: true,
            });
        } else {
            files.push(FileBudgetDto {
                name: file_name.to_string(),
                chars: 0,
                est_tokens: 0,
                stale_days: 0,
                exists: false,
            });
        }
    }

    if let Some(block) = handoff_block {
        let chars = block.chars().count();
        let est_tokens = estimate_tokens(block);
        let stale_days = latest_entry_timestamp(block)
            .map(|dt| (now - dt).num_days().max(0))
            .unwrap_or(0);
        files.push(FileBudgetDto {
            name: "HANDOFF_BLOCK".to_string(),
            chars,
            est_tokens,
            stale_days,
            exists: true,
        });
    }

    let total_chars: usize = files.iter().map(|f| f.chars).sum();
    let est_tokens: usize = files.iter().map(|f| f.est_tokens).sum();
    let stale_days = files
        .iter()
        .filter(|f| f.exists)
        .map(|f| f.stale_days)
        .max()
        .unwrap_or(0);
    let needs_slimming = est_tokens >= budget_threshold_tokens;

    Ok(ContextHealthDto {
        project_id: project_id.to_string(),
        total_chars,
        est_tokens,
        stale_days,
        needs_slimming,
        files,
    })
}

pub fn summarize_budget(health: &ContextHealthDto) -> ContextBudgetSummary {
    ContextBudgetSummary {
        total_chars: health.total_chars,
        est_tokens: health.est_tokens,
        stale_days: health.stale_days,
        needs_slimming: health.needs_slimming,
    }
}

pub fn slim_and_archive(
    data_root: &Path,
    slug: &str,
    req: SlimContextRequest,
) -> WpResult<SlimContextResponse> {
    let dir = project_dir(data_root, slug)?;
    let archive_dir = dir.join("archive");
    let keep_last_n = req.keep_last_n.unwrap_or(5);
    let max_age_days = req.max_age_days.unwrap_or(14) as i64;
    let now = Utc::now();

    let targets = [
        ("STATUS.md", "## Recent Handoffs", "STATUS"),
        ("MEMORY.md", "## Entries", "MEMORY"),
    ];

    let mut before_chars = 0usize;
    let mut after_chars = 0usize;
    let mut before_tokens = 0usize;
    let mut after_tokens = 0usize;
    let mut archived_entries = 0usize;
    let mut archive_files: Vec<String> = Vec::new();

    for (file_name, section_header, archive_prefix) in targets {
        let path = dir.join(file_name);
        if !path.exists() {
            continue;
        }
        let raw = std::fs::read_to_string(&path)?;
        before_chars += raw.chars().count();
        before_tokens += estimate_tokens(&raw);

        let Some(ParsedSection {
            preamble,
            pinned_intro,
            entries,
            prior_archived_count,
            prior_archived_files,
        }) = parse_section_entries(&raw, section_header)
        else {
            after_chars += raw.chars().count();
            after_tokens += estimate_tokens(&raw);
            continue;
        };

        // Rank only timestamped entries by timestamp descending (tie-break: original order).
        // Undated entries (timestamp == None) are always retained intact and do not consume keep_last_n slots.
        let mut ranked_indices: Vec<usize> = (0..entries.len())
            .filter(|&i| entries[i].timestamp.is_some())
            .collect();
        ranked_indices.sort_by(|&a, &b| {
            let ta = entries[a].timestamp;
            let tb = entries[b].timestamp;
            tb.cmp(&ta).then_with(|| a.cmp(&b))
        });

        let mut keep_flags = vec![false; entries.len()];
        for (idx, entry) in entries.iter().enumerate() {
            if entry.timestamp.is_none() {
                keep_flags[idx] = true;
            }
        }
        for (rank, &idx) in ranked_indices.iter().enumerate() {
            let age_ok = entries[idx]
                .timestamp
                .map(|dt| (now - dt).num_days().max(0) <= max_age_days)
                .unwrap_or(true);
            if rank < keep_last_n && age_ok {
                keep_flags[idx] = true;
            }
        }

        let mut kept = Vec::new();
        let mut to_archive = Vec::new();
        for (idx, entry) in entries.into_iter().enumerate() {
            if keep_flags[idx] {
                kept.push(entry);
            } else {
                to_archive.push(entry);
            }
        }

        if to_archive.is_empty() {
            after_chars += raw.chars().count();
            after_tokens += estimate_tokens(&raw);
            continue;
        }

        archived_entries += to_archive.len();

        let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for entry in &to_archive {
            let ym = entry.timestamp.unwrap_or(now).format("%Y-%m").to_string();
            grouped.entry(ym).or_default().push(entry.raw.clone());
        }

        let mut new_doc = String::new();
        let pre_trimmed = preamble.trim_end();
        new_doc.push_str(pre_trimmed);
        if !pre_trimmed.is_empty() {
            new_doc.push_str("\n\n");
        }
        new_doc.push_str(section_header);
        new_doc.push('\n');
        if !pinned_intro.is_empty() {
            new_doc.push('\n');
            new_doc.push_str(&pinned_intro);
            new_doc.push('\n');
        }

        let mut all_archived_files: BTreeSet<String> = prior_archived_files;
        let mut latest_archive_rel = String::new();
        for (ym, blocks) in &grouped {
            let arch_filename = format!("{archive_prefix}_archive_{ym}.md");
            let rel_path = format!("archive/{arch_filename}");
            latest_archive_rel = rel_path.clone();
            all_archived_files.insert(rel_path.clone());
            if !archive_files.contains(&rel_path) {
                archive_files.push(rel_path);
            }
            if !req.dry_run {
                std::fs::create_dir_all(&archive_dir)?;
                let arch_path = archive_dir.join(&arch_filename);
                let mut arch_content = if arch_path.exists() {
                    std::fs::read_to_string(&arch_path)?
                } else {
                    format!("# {archive_prefix} Archive ({ym})\n")
                };
                if !arch_content.ends_with('\n') {
                    arch_content.push('\n');
                }
                for block in blocks {
                    arch_content.push('\n');
                    arch_content.push_str(block.trim());
                    arch_content.push('\n');
                }
                atomic_write(&arch_path, &arch_content)?;
            }
        }

        let cumulative_count = prior_archived_count + to_archive.len();
        let primary_file = all_archived_files
            .iter()
            .next_back()
            .cloned()
            .unwrap_or(latest_archive_rel);
        let files_list: Vec<String> = all_archived_files.into_iter().collect();
        let marker_line = if files_list.len() > 1 {
            format!(
                "\n<!-- wp:archived count=\"{}\" file=\"{}\" files=\"{}\" -->\n",
                cumulative_count,
                primary_file,
                files_list.join(",")
            )
        } else {
            format!(
                "\n<!-- wp:archived count=\"{}\" file=\"{}\" -->\n",
                cumulative_count, primary_file
            )
        };
        new_doc.push_str(&marker_line);
        for entry in kept {
            new_doc.push('\n');
            new_doc.push_str(entry.raw.trim());
            new_doc.push('\n');
        }

        after_chars += new_doc.chars().count();
        after_tokens += estimate_tokens(&new_doc);

        if !req.dry_run {
            atomic_write(&path, &new_doc)?;
        }
    }

    Ok(SlimContextResponse {
        dry_run: req.dry_run,
        archived_entries,
        archive_files,
        before_chars,
        after_chars,
        before_tokens,
        after_tokens,
    })
}

struct ParsedEntry {
    timestamp: Option<DateTime<Utc>>,
    raw: String,
}

fn extract_attr_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=\"");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn parse_archived_marker(trimmed: &str, total_count: &mut usize, files: &mut BTreeSet<String>) {
    if let Some(count_str) = extract_attr_value(trimmed, "count") {
        if let Ok(c) = count_str.trim().parse::<usize>() {
            *total_count = total_count.saturating_add(c);
        }
    }
    for attr in ["files", "file"] {
        if let Some(val) = extract_attr_value(trimmed, attr) {
            for part in val.split(',') {
                let clean = part.trim();
                if !clean.is_empty() {
                    files.insert(clean.to_string());
                }
            }
        }
    }
}

struct ParsedSection {
    preamble: String,
    pinned_intro: String,
    entries: Vec<ParsedEntry>,
    prior_archived_count: usize,
    prior_archived_files: BTreeSet<String>,
}

fn parse_section_entries(content: &str, section_header: &str) -> Option<ParsedSection> {
    let (preamble, rest) = content.split_once(section_header)?;
    let mut intro_lines: Vec<&str> = Vec::new();
    let mut entries = Vec::new();
    let mut current_lines: Vec<&str> = Vec::new();
    let mut current_ts: Option<DateTime<Utc>> = None;
    let mut in_entries = false;
    let mut prior_archived_count = 0usize;
    let mut prior_archived_files = BTreeSet::new();

    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("<!-- wp:archived") {
            parse_archived_marker(
                trimmed,
                &mut prior_archived_count,
                &mut prior_archived_files,
            );
            continue;
        }
        if trimmed.starts_with("### ") {
            if !current_lines.is_empty() {
                entries.push(ParsedEntry {
                    timestamp: current_ts,
                    raw: current_lines.join("\n").trim().to_string(),
                });
                current_lines.clear();
            }
            in_entries = true;
            current_ts = if trimmed.starts_with("### [") {
                extract_bracket_timestamp(trimmed)
            } else {
                None
            };
            current_lines.push(line);
        } else if in_entries {
            current_lines.push(line);
        } else {
            intro_lines.push(line);
        }
    }

    if !current_lines.is_empty() {
        entries.push(ParsedEntry {
            timestamp: current_ts,
            raw: current_lines.join("\n").trim().to_string(),
        });
    }

    let pinned_intro = intro_lines.join("\n").trim().to_string();
    Some(ParsedSection {
        preamble: preamble.to_string(),
        pinned_intro,
        entries,
        prior_archived_count,
        prior_archived_files,
    })
}

fn extract_bracket_timestamp(line: &str) -> Option<DateTime<Utc>> {
    let start = line.find('[')?;
    let rest = &line[start + 1..];
    let end = rest.find(']')?;
    let ts_str = rest[..end].trim();
    DateTime::parse_from_rfc3339(ts_str)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn latest_entry_timestamp(content: &str) -> Option<DateTime<Utc>> {
    let mut latest: Option<DateTime<Utc>> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("### [") {
            if let Some(dt) = extract_bracket_timestamp(trimmed) {
                if latest.is_none_or(|prev| dt > prev) {
                    latest = Some(dt);
                }
            }
        }
    }
    latest
}

fn compute_file_stale_days(path: &Path, content: &str, now: DateTime<Utc>) -> i64 {
    if let Some(dt) = latest_entry_timestamp(content) {
        return (now - dt).num_days().max(0);
    }
    if let Ok(meta) = std::fs::metadata(path) {
        if let Ok(modified) = meta.modified() {
            let dt: DateTime<Utc> = modified.into();
            return (now - dt).num_days().max(0);
        }
    }
    0
}
