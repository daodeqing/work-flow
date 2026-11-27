use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use uuid::Uuid;

use crate::config::ResolvedClientRoots;
use crate::db::execute_batch_with_retry;
use crate::dto::common::ClientSource;
use crate::dto::sync::{
    DiscoverSkillsRequest, DiscoverSkillsResponse, DiscoveredSkillDto, GlobalRulesDto,
    ImportSkillsRequest, ImportSkillsResponse, SkillSummaryDto, UpdateGlobalRulesRequest,
};
use crate::error::{WpError, WpResult};
use crate::projects::{normalize_path_key, path_starts_with_boundary};
use crate::workspace::{
    atomic_write, is_windows_reserved_device_name, slugify, strip_verbatim_prefix, validate_slug,
};

const MAX_SCAN_DEPTH: usize = 3;

#[derive(Debug, Clone)]
struct ScanRoot {
    client: ClientSource,
    path: PathBuf,
}

pub fn discover_skills(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: DiscoverSkillsRequest,
) -> WpResult<DiscoverSkillsResponse> {
    let scan_roots = match req.roots {
        Some(custom) => custom
            .into_iter()
            .filter_map(|r| {
                let trimmed = r.path.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(ScanRoot {
                        client: r.client,
                        path: PathBuf::from(trimmed),
                    })
                }
            })
            .collect(),
        None => default_scan_roots(roots),
    };

    let ssot_skills_dir = data_root.join("ssot").join("skills");
    let mut raw_candidates: Vec<DiscoveredSkillDto> = Vec::new();

    for root in &scan_roots {
        if !root.path.exists() {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&root.path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let root_is_junction = std::fs::symlink_metadata(&root.path)
            .map(|m| is_reparse_or_symlink(&m))
            .unwrap_or(false);
        let mut visited_dirs: HashMap<String, bool> = HashMap::new();
        if let Ok(canon_root) = std::fs::canonicalize(&root.path) {
            visited_dirs.insert(
                normalize_path_key(&strip_verbatim_prefix(&canon_root)),
                !root_is_junction,
            );
        }
        scan_skill_dir(
            &root.path,
            root.client,
            root_is_junction,
            0,
            &ssot_skills_dir,
            &mut visited_dirs,
            &mut raw_candidates,
        );
    }

    // 1. Deduplicate by canonical path key, preferring non-junction entries
    let mut by_canon: Vec<DiscoveredSkillDto> = Vec::new();
    let mut canon_index: HashMap<String, usize> = HashMap::new();
    for item in raw_candidates {
        let key = normalize_path_key(&item.canonical_path);
        if let Some(&idx) = canon_index.get(&key) {
            if by_canon[idx].is_junction && !item.is_junction {
                by_canon[idx] = item;
            }
        } else {
            canon_index.insert(key, by_canon.len());
            by_canon.push(item);
        }
    }

    // 2. Deduplicate by skill slug name, preferring non-junction entries
    let mut skills: Vec<DiscoveredSkillDto> = Vec::new();
    let mut name_index: HashMap<String, usize> = HashMap::new();
    for item in by_canon {
        if let Some(&idx) = name_index.get(&item.name) {
            if skills[idx].is_junction && !item.is_junction {
                skills[idx] = item;
            }
        } else {
            name_index.insert(item.name.clone(), skills.len());
            skills.push(item);
        }
    }

    Ok(DiscoverSkillsResponse { skills })
}

fn default_scan_roots(roots: &ResolvedClientRoots) -> Vec<ScanRoot> {
    let mut out = Vec::new();
    if let Some(ref p) = roots.agents_skills_dir {
        out.push(ScanRoot {
            client: ClientSource::Manual,
            path: p.clone(),
        });
    }
    if let Some(ref g) = roots.gemini_root {
        out.push(ScanRoot {
            client: ClientSource::Antigravity,
            path: g.join("config").join("skills"),
        });
    }
    if let Some(ref ag) = roots.antigravity_root {
        out.push(ScanRoot {
            client: ClientSource::Antigravity,
            path: ag.join("skills"),
        });
    }
    if let Some(ref c) = roots.codex_home {
        out.push(ScanRoot {
            client: ClientSource::Codex,
            path: c.join("skills"),
        });
    }
    if let Some(ref c) = roots.cindy_home {
        out.push(ScanRoot {
            client: ClientSource::Cindy,
            path: c.join("skills"),
        });
    }
    if let Some(ref cg) = roots.cindy_global_home {
        out.push(ScanRoot {
            client: ClientSource::Cindy,
            path: cg.join("skills"),
        });
    }
    if let Some(ref cl) = roots.claude_home {
        out.push(ScanRoot {
            client: ClientSource::Claude,
            path: cl.join("skills"),
        });
    }
    if let Some(ref t3) = roots.t3_export_dir {
        out.push(ScanRoot {
            client: ClientSource::T3,
            path: t3.join("skills"),
        });
    }
    if let Some(ref h) = roots.hermes_skills_dir {
        out.push(ScanRoot {
            client: ClientSource::Manual,
            path: h.clone(),
        });
    }
    out
}

pub(crate) fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn should_skip_dir_name(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules" || name == "__pycache__" || name == "target"
}

fn skill_slugify(raw_name: &str, dir_name: &str) -> String {
    let slug = slugify(raw_name, dir_name);
    if is_windows_reserved_device_name(&slug) {
        format!("{slug}-skill")
    } else {
        slug
    }
}

fn scan_skill_dir(
    dir: &Path,
    client: ClientSource,
    parent_is_junction: bool,
    depth: usize,
    ssot_skills_dir: &Path,
    visited_dirs: &mut HashMap<String, bool>,
    out: &mut Vec<DiscoveredSkillDto>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };

    let mut entries: Vec<(bool, PathBuf, String, String, String)> = Vec::new();
    for entry_path in rd.filter_map(|e| e.ok().map(|de| de.path())) {
        let Some(dir_name) = entry_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if should_skip_dir_name(dir_name) {
            continue;
        }

        let Ok(smeta) = std::fs::symlink_metadata(&entry_path) else {
            continue;
        };
        let entry_is_junction = parent_is_junction || is_reparse_or_symlink(&smeta);

        // Broken NTFS junctions or unreadable targets fail std::fs::metadata; skip gracefully
        let Ok(meta) = std::fs::metadata(&entry_path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }

        if entry_path.join(".codex-system-skills.marker").exists() {
            continue;
        }

        let Ok(canon_buf) = std::fs::canonicalize(&entry_path) else {
            continue;
        };
        let canon_display = strip_verbatim_prefix(&canon_buf);
        let canon_key = normalize_path_key(&canon_display);
        entries.push((
            entry_is_junction,
            entry_path.clone(),
            dir_name.to_string(),
            canon_display,
            canon_key,
        ));
    }

    // Visit non-junction real directories before junctions at the same level
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    for (entry_is_junction, entry_path, dir_name, canon_display, canon_key) in entries {
        let is_real = !entry_is_junction;
        if let Some(&prev_real) = visited_dirs.get(&canon_key) {
            if prev_real || !is_real {
                continue;
            }
        }
        visited_dirs.insert(canon_key, is_real);

        let skill_md = entry_path.join("SKILL.md");
        if std::fs::metadata(&skill_md).is_ok_and(|m| m.is_file()) {
            let (fm_name, fm_desc) = parse_skill_frontmatter(&skill_md).unwrap_or_default();
            let raw_name = fm_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dir_name);
            let slug = skill_slugify(raw_name, &dir_name);
            if validate_slug(&slug).is_err() {
                continue;
            }
            let already_in_ssot = ssot_skills_dir.join(&slug).join("SKILL.md").exists();
            out.push(DiscoveredSkillDto {
                name: slug,
                description: fm_desc,
                source_client: client,
                path: strip_verbatim_prefix(&entry_path),
                canonical_path: canon_display,
                already_in_ssot,
                is_junction: entry_is_junction,
            });
        } else if depth < MAX_SCAN_DEPTH {
            scan_skill_dir(
                &entry_path,
                client,
                entry_is_junction,
                depth + 1,
                ssot_skills_dir,
                visited_dirs,
                out,
            );
        }
    }
}

pub fn import_skills(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: ImportSkillsRequest,
) -> WpResult<ImportSkillsResponse> {
    let ssot_skills_root = data_root.join("ssot").join("skills");
    std::fs::create_dir_all(&ssot_skills_root)?;
    let tmp_root = data_root.join("tmp");
    std::fs::create_dir_all(&tmp_root)?;

    let scan_roots = default_scan_roots(roots);
    let mut imported: Vec<SkillSummaryDto> = Vec::new();
    let mut skipped = 0usize;
    let mut seen_slugs: HashSet<String> = HashSet::new();

    for raw_path in req.canonical_paths {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(WpError::PathSafety(
                "invalid canonical_path in import_skills".to_string(),
            ));
        }

        let canon_src = std::fs::canonicalize(trimmed).map_err(|err| {
            WpError::NotFound(format!("skill directory '{trimmed}' unavailable: {err}"))
        })?;
        if !std::fs::metadata(&canon_src).is_ok_and(|m| m.is_dir()) {
            return Err(WpError::Validation(format!(
                "skill path '{}' is not a directory",
                canon_src.display()
            )));
        }

        let skill_md = canon_src.join("SKILL.md");
        if !std::fs::metadata(&skill_md).is_ok_and(|m| m.is_file()) {
            return Err(WpError::Validation(format!(
                "skill directory '{}' is missing SKILL.md",
                canon_src.display()
            )));
        }

        let dir_name = canon_src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("skill");
        let (fm_name, fm_desc) = parse_skill_frontmatter(&skill_md)?;
        let raw_name = fm_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(dir_name);
        let slug = skill_slugify(raw_name, dir_name);
        validate_slug(&slug)?;

        let dest_dir = ssot_skills_root.join(&slug);
        if dest_dir.join("SKILL.md").exists() || !seen_slugs.insert(slug.clone()) {
            skipped += 1;
            continue;
        }

        let stage_dir = tmp_root.join(format!("skill-{}", Uuid::new_v4()));
        let mut active_ancestors = HashSet::new();
        active_ancestors.insert(normalize_path_key(&strip_verbatim_prefix(&canon_src)));
        if let Err(err) = copy_dir_lossless(&canon_src, &stage_dir, &mut active_ancestors) {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(err);
        }

        if dest_dir.exists() {
            let _ = std::fs::remove_dir_all(&dest_dir);
        }
        if let Err(err) = rename_dir_with_retry(&stage_dir, &dest_dir) {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(err);
        }

        let canonical_origin = strip_verbatim_prefix(&canon_src);
        let source_client = infer_client_from_path(&canonical_origin, &scan_roots);
        let ssot_path = strip_verbatim_prefix(&dest_dir);
        let imported_at = Utc::now().to_rfc3339();

        execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
        let db_res = (|| -> WpResult<()> {
            conn.execute(
                "INSERT INTO ssot_skills (
                    name, description, source_client, ssot_path, canonical_origin, imported_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(name) DO UPDATE SET
                    description = excluded.description,
                    source_client = COALESCE(excluded.source_client, ssot_skills.source_client),
                    ssot_path = excluded.ssot_path,
                    canonical_origin = COALESCE(excluded.canonical_origin, ssot_skills.canonical_origin),
                    imported_at = excluded.imported_at",
                params![
                    slug,
                    fm_desc,
                    source_client.map(|c| c.as_str()),
                    ssot_path,
                    canonical_origin,
                    imported_at,
                ],
            )?;
            Ok(())
        })();
        match db_res {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }

        imported.push(SkillSummaryDto {
            name: slug,
            description: fm_desc,
            source_client,
            ssot_path,
            canonical_origin: Some(canonical_origin),
            imported_at,
        });
    }

    Ok(ImportSkillsResponse { imported, skipped })
}

pub fn list_skills(conn: &Connection, data_root: &Path) -> WpResult<Vec<SkillSummaryDto>> {
    let mut map: BTreeMap<String, SkillSummaryDto> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT name, description, source_client, ssot_path, canonical_origin, imported_at
         FROM ssot_skills
         ORDER BY name ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let client_str: Option<String> = r.get(2)?;
        Ok(SkillSummaryDto {
            name: r.get(0)?,
            description: r.get(1)?,
            source_client: client_str.as_deref().and_then(ClientSource::from_db_str),
            ssot_path: r.get(3)?,
            canonical_origin: r.get(4)?,
            imported_at: r.get(5)?,
        })
    })?;
    for row in rows {
        let dto = row?;
        map.insert(dto.name.clone(), dto);
    }

    // Also include SSOT skill directories authored directly (e.g. via promote_knowledge)
    let ssot_skills_root = data_root.join("ssot").join("skills");
    if ssot_skills_root.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&ssot_skills_root) {
            for entry in rd.flatten() {
                let path = entry.path();
                let skill_md = path.join("SKILL.md");
                if !path.is_dir() || !skill_md.is_file() {
                    continue;
                }
                let Some(folder_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if map.contains_key(folder_name) {
                    continue;
                }
                let (_, desc) = parse_skill_frontmatter(&skill_md).unwrap_or_default();
                let imported_at = std::fs::metadata(&skill_md)
                    .and_then(|m| m.modified())
                    .map(|t| DateTime::<Utc>::from(t).to_rfc3339())
                    .unwrap_or_else(|_| Utc::now().to_rfc3339());
                map.insert(
                    folder_name.to_string(),
                    SkillSummaryDto {
                        name: folder_name.to_string(),
                        description: desc,
                        source_client: None,
                        ssot_path: strip_verbatim_prefix(&path),
                        canonical_origin: None,
                        imported_at,
                    },
                );
            }
        }
    }

    Ok(map.into_values().collect())
}

pub fn get_global_rules(data_root: &Path) -> WpResult<GlobalRulesDto> {
    let path = data_root.join("ssot").join("global_rules.md");
    if !path.exists() {
        return Ok(GlobalRulesDto {
            content: String::new(),
            updated_at: None,
        });
    }
    let content = std::fs::read_to_string(&path)?;
    let updated_at = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());
    Ok(GlobalRulesDto {
        content,
        updated_at,
    })
}

pub fn update_global_rules(
    data_root: &Path,
    req: UpdateGlobalRulesRequest,
) -> WpResult<GlobalRulesDto> {
    crate::sync::managed_block::validate_no_managed_markers(&req.content, "global_rules.md")?;
    let path = data_root.join("ssot").join("global_rules.md");
    let normalized = if req.content.is_empty() || req.content.ends_with('\n') {
        req.content
    } else {
        format!("{}\n", req.content)
    };
    atomic_write(&path, &normalized)?;
    get_global_rules(data_root)
}

fn infer_client_from_path(canonical_path: &str, scan_roots: &[ScanRoot]) -> Option<ClientSource> {
    let path_key = normalize_path_key(canonical_path);
    for root in scan_roots {
        if let Ok(canon_root) = std::fs::canonicalize(&root.path) {
            let root_key = normalize_path_key(&strip_verbatim_prefix(&canon_root));
            if !root_key.is_empty() && path_starts_with_boundary(&path_key, &root_key) {
                return Some(root.client);
            }
        }
    }
    None
}

pub(crate) fn copy_dir_lossless(
    src: &Path,
    dst: &Path,
    active_ancestors: &mut HashSet<String>,
) -> WpResult<()> {
    copy_dir_lossless_inner(src, dst, active_ancestors, false)
}

pub(crate) fn copy_dir_backup_no_reparse(
    src: &Path,
    dst: &Path,
    active_ancestors: &mut HashSet<String>,
) -> WpResult<()> {
    copy_dir_lossless_inner(src, dst, active_ancestors, true)
}

fn copy_dir_lossless_inner(
    src: &Path,
    dst: &Path,
    active_ancestors: &mut HashSet<String>,
    skip_inner_reparse: bool,
) -> WpResult<()> {
    std::fs::create_dir_all(dst)?;
    let mut entries: Vec<std::fs::DirEntry> =
        std::fs::read_dir(src)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == ".git" {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);

        if skip_inner_reparse {
            let Ok(smeta) = std::fs::symlink_metadata(&src_path) else {
                continue;
            };
            if is_reparse_or_symlink(&smeta) {
                // Never dereference inner junctions/symlinks during backup
                continue;
            }
        }

        let Ok(meta) = std::fs::metadata(&src_path) else {
            // Skip broken symlinks/reparse points cleanly
            continue;
        };
        if meta.is_dir() {
            let canon_child = std::fs::canonicalize(&src_path)?;
            let child_key = normalize_path_key(&strip_verbatim_prefix(&canon_child));
            if !active_ancestors.insert(child_key.clone()) {
                return Err(WpError::PathSafety(format!(
                    "cyclic directory link detected in skill: '{}'",
                    strip_verbatim_prefix(&src_path)
                )));
            }
            let res = copy_dir_lossless_inner(
                &src_path,
                &dst_path,
                active_ancestors,
                skip_inner_reparse,
            );
            active_ancestors.remove(&child_key);
            res?;
        } else if meta.is_file() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

pub(crate) fn rename_dir_with_retry(src: &Path, dst: &Path) -> WpResult<()> {
    for attempt in 0..5 {
        match std::fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && attempt < 4 => {
                std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1) as u64));
            }
            Err(err) => return Err(WpError::Io(err.to_string())),
        }
    }
    Ok(())
}

pub(crate) fn parse_skill_frontmatter(skill_md_path: &Path) -> WpResult<(Option<String>, String)> {
    let raw_bytes = std::fs::read(skill_md_path)?;
    let raw_text = String::from_utf8_lossy(&raw_bytes);
    let text = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);

    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let Some(first_non_empty) = lines.iter().position(|l| !l.trim().is_empty()) else {
        return Ok((None, String::new()));
    };
    if lines[first_non_empty].trim() != "---" {
        return Ok((None, String::new()));
    }

    let mut end_idx = None;
    for (idx, line) in lines.iter().enumerate().skip(first_non_empty + 1) {
        let t = line.trim();
        if t == "---" || t == "..." {
            end_idx = Some(idx);
            break;
        }
    }
    let Some(end) = end_idx else {
        return Ok((None, String::new()));
    };

    let fm_lines = &lines[first_non_empty + 1..end];
    let mut name: Option<String> = None;
    let mut description = String::new();

    let mut i = 0usize;
    while i < fm_lines.len() {
        let line = fm_lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        // Only parse top-level (non-indented) YAML keys
        if line.starts_with(' ') || line.starts_with('\t') {
            i += 1;
            continue;
        }
        if let Some((k_raw, v_raw)) = line.split_once(':') {
            let key = k_raw.trim();
            let val_trimmed = v_raw.trim();

            if is_yaml_block_scalar(val_trimmed) {
                let folded = val_trimmed.starts_with('>');
                let mut block_lines: Vec<&str> = Vec::new();
                i += 1;
                while i < fm_lines.len() {
                    let sub = fm_lines[i];
                    if sub.trim().is_empty() {
                        block_lines.push("");
                        i += 1;
                        continue;
                    }
                    if sub.starts_with(' ') || sub.starts_with('\t') {
                        block_lines.push(sub);
                        i += 1;
                    } else {
                        break;
                    }
                }
                let parsed_block = render_yaml_block(&block_lines, folded);
                match key {
                    "name" => {
                        if !parsed_block.is_empty() {
                            name = Some(parsed_block);
                        }
                    }
                    "description" => {
                        description = parsed_block;
                    }
                    _ => {}
                }
                continue;
            } else {
                let parsed = unquote_yaml_scalar(val_trimmed);
                match key {
                    "name" => {
                        if !parsed.is_empty() {
                            name = Some(parsed);
                        }
                    }
                    "description" => {
                        description = parsed;
                    }
                    _ => {}
                }
            }
        }
        i += 1;
    }

    Ok((name, description))
}

fn is_yaml_block_scalar(val: &str) -> bool {
    matches!(val, "|" | "|-" | "|+" | ">" | ">-" | ">+")
}

fn render_yaml_block(lines: &[&str], folded: bool) -> String {
    let min_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);

    let stripped: Vec<&str> = lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                ""
            } else if l.len() >= min_indent {
                &l[min_indent..]
            } else {
                l.trim_start()
            }
        })
        .collect();

    if folded {
        let mut out = String::new();
        for line in &stripped {
            if line.is_empty() {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
            } else {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push(' ');
                }
                out.push_str(line.trim_end());
            }
        }
        out.trim().to_string()
    } else {
        stripped.join("\n").trim().to_string()
    }
}

fn unquote_yaml_scalar(val: &str) -> String {
    if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
        let inner = &val[1..val.len() - 1];
        return inner
            .replace(r#"\""#, "\"")
            .replace(r"\\", "\\")
            .replace(r"\n", "\n");
    }
    if val.len() >= 2 && val.starts_with('\'') && val.ends_with('\'') {
        let inner = &val[1..val.len() - 1];
        return inner.replace("''", "'");
    }
    val.to_string()
}
