use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use wp_core::dto::workbench::{
    InstallSkillBundleRequest, InstallSkillBundleResponse, InstallSkillFileInput,
};
use wp_core::workspace::{slugify, strip_verbatim_prefix};
use zip::ZipArchive;

use crate::error::ApiError;
use crate::state::AppState;

const MAX_ARCHIVE_DOWNLOAD_BYTES: usize = 15 * 1024 * 1024;
const MAX_SINGLE_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SKILL_TOTAL_BYTES: usize = 5 * 1024 * 1024;
const MAX_SKILL_FILES: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSearchItemDto {
    pub id: String,
    pub name: String,
    pub owner_repo: String,
    pub description: String,
    pub stars: u64,
    pub url: String,
    pub install_source: String,
    pub curated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSearchResponseDto {
    pub query: String,
    pub items: Vec<SkillSearchItemDto>,
    pub from_cache_or_curated: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SkillSearchQuery {
    #[serde(default)]
    pub q: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreviewSkillInstallRequest {
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillInstallCandidateDto {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub rel_dir: String,
    pub file_count: usize,
    pub total_bytes: usize,
    pub file_paths: Vec<String>,
    pub skill_md_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewSkillInstallResponse {
    pub source_type: String,
    pub source_label: String,
    pub source_repo: Option<String>,
    pub source_url: Option<String>,
    pub recommended_slug: Option<String>,
    pub skills: Vec<SkillInstallCandidateDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExecuteSkillInstallRequest {
    pub source: String,
    #[serde(default)]
    pub skill_slug: Option<String>,
    #[serde(default)]
    pub target_clients: Vec<String>,
    #[serde(default)]
    pub target_project_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSkillSource {
    GitHubRepo {
        owner: String,
        repo: String,
        git_ref: Option<String>,
        subpath: Option<String>,
        skill_hint: Option<String>,
    },
    RawMarkdownUrl {
        url: String,
        skill_hint: Option<String>,
    },
    LocalDir {
        path: PathBuf,
        skill_hint: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct ExtractedSkillBundle {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub rel_dir: String,
    pub files: Vec<InstallSkillFileInput>,
}

const CURATED_SKILL_REPOS: &[(&str, &str, &str)] = &[
    (
        "anthropics/skills",
        "Official Anthropic repository of reusable Agent Skills (SKILL.md).",
        "anthropics/skills",
    ),
    (
        "vercel-labs/agent-skills",
        "Vercel engineering Agent Skills for React, Next.js, web design & deployment.",
        "vercel-labs/agent-skills",
    ),
    (
        "obra/superpowers",
        "Battle-tested TDD, brainstorming, debugging, and subagent coding workflows.",
        "obra/superpowers",
    ),
    (
        "ComposioHQ/awesome-claude-skills",
        "Curated collection of community Claude & Codex SKILL.md modules.",
        "ComposioHQ/awesome-claude-skills",
    ),
    (
        "openai/skills",
        "Official Codex skills catalog and conventions.",
        "openai/skills",
    ),
];

struct ParsedSkillFrontmatter {
    name: String,
    description: String,
}

fn parse_skill_md_frontmatter(raw: &str, fallback_name: &str) -> ParsedSkillFrontmatter {
    let mut name: Option<String> = None;
    let mut description = String::new();
    let normalized = raw.replace("\r\n", "\n");
    if let Some(after_start) = normalized.strip_prefix("---\n") {
        if let Some(end_idx) = after_start.find("\n---") {
            let fm_block = &after_start[..end_idx];
            for line in fm_block.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v
                        .trim()
                        .trim_matches(|c| c == '"' || c == '\'')
                        .trim()
                        .to_string();
                    if key == "name" && !val.is_empty() {
                        name = Some(val);
                    } else if key == "description" && !val.is_empty() {
                        description = val;
                    }
                }
            }
        }
    }
    if description.is_empty() {
        for line in normalized.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("---") || trimmed.starts_with('#') {
                continue;
            }
            description = trimmed.chars().take(240).collect();
            break;
        }
    }
    ParsedSkillFrontmatter {
        name: name.unwrap_or_else(|| fallback_name.to_string()),
        description,
    }
}

fn host_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn clean_token_arg(raw: &str) -> &str {
    raw.trim_matches(|c| c == '"' || c == '\'' || c == '`')
}

fn validate_repo_segment(seg: &str) -> Option<String> {
    let trimmed = seg.trim().trim_end_matches(".git");
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn parse_install_source(input: &str) -> Result<ParsedSkillSource, ApiError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ApiError::validation("skill source cannot be empty"));
    }

    // 1. Parse common CLI snippets purely as structured text (NEVER execute shell/npx).
    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .map(|s| clean_token_arg(s).to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut skill_hint: Option<String> = None;
    let mut main_target = trimmed.to_string();

    if tokens.len() >= 2
        && (matches!(
            tokens[0].as_str(),
            "npx" | "pnpm" | "bunx" | "yarn" | "uvx" | "skills"
        ) || tokens.iter().any(|t| t == "add"))
    {
        let mut positional: Vec<String> = Vec::new();
        let mut idx = 0usize;
        while idx < tokens.len() {
            let tok = &tokens[idx];
            if idx == 0 && matches!(tok.as_str(), "npx" | "pnpm" | "bunx" | "yarn" | "uvx") {
                idx += 1;
                continue;
            }
            if tok == "dlx" || tok == "skills" || tok == "add" || tok == "-y" || tok == "--yes" {
                idx += 1;
                continue;
            }
            if tok == "--skill" || tok == "-s" {
                if let Some(val) = tokens.get(idx + 1) {
                    skill_hint = Some(val.clone());
                    idx += 2;
                    continue;
                }
            } else if let Some(val) = tok.strip_prefix("--skill=") {
                skill_hint = Some(val.to_string());
                idx += 1;
                continue;
            }
            if !tok.starts_with('-') {
                positional.push(tok.clone());
            }
            idx += 1;
        }
        if let Some(first_pos) = positional.into_iter().next() {
            main_target = first_pos;
        }
    }

    let main_clean = clean_token_arg(&main_target).trim().to_string();

    // 2. Local directory path (strictly checked)
    if main_clean.starts_with("~/")
        || main_clean.starts_with('/')
        || (main_clean.len() >= 3
            && main_clean.as_bytes()[1] == b':'
            && (main_clean.as_bytes()[2] == b'\\' || main_clean.as_bytes()[2] == b'/'))
    {
        let expanded = if let Some(rest) = main_clean.strip_prefix("~/") {
            let home = host_home_dir()
                .ok_or_else(|| ApiError::validation("cannot resolve home directory for ~/"))?;
            home.join(rest)
        } else {
            PathBuf::from(&main_clean)
        };
        if expanded
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(ApiError::validation(
                "local skill path cannot contain '..' traversal",
            ));
        }
        return Ok(ParsedSkillSource::LocalDir {
            path: expanded,
            skill_hint,
        });
    }

    // 3. Raw markdown / SKILL.md URL or skills.sh URL or GitHub URL
    if main_clean.starts_with("https://") || main_clean.starts_with("http://") {
        let lower = main_clean.to_ascii_lowercase();
        if lower.starts_with("https://raw.githubusercontent.com/") || lower.ends_with("/skill.md") {
            return Ok(ParsedSkillSource::RawMarkdownUrl {
                url: main_clean,
                skill_hint,
            });
        }
        let after_scheme = main_clean
            .strip_prefix("https://")
            .or_else(|| main_clean.strip_prefix("http://"))
            .unwrap_or("");
        let no_query = after_scheme
            .split(['?', '#'])
            .next()
            .unwrap_or(after_scheme)
            .trim_end_matches('/');
        let parts: Vec<&str> = no_query.split('/').collect();
        if parts
            .first()
            .is_some_and(|h| h.eq_ignore_ascii_case("skills.sh"))
            && parts.len() >= 3
        {
            let owner = validate_repo_segment(parts[1])
                .ok_or_else(|| ApiError::validation("invalid owner in skills.sh URL"))?;
            let repo = validate_repo_segment(parts[2])
                .ok_or_else(|| ApiError::validation("invalid repo in skills.sh URL"))?;
            let hint = skill_hint.or_else(|| parts.get(3).map(|s| s.to_string()));
            return Ok(ParsedSkillSource::GitHubRepo {
                owner,
                repo,
                git_ref: None,
                subpath: None,
                skill_hint: hint,
            });
        }
        if parts.first().is_some_and(|h| {
            h.eq_ignore_ascii_case("github.com") || h.eq_ignore_ascii_case("www.github.com")
        }) && parts.len() >= 3
        {
            let owner = validate_repo_segment(parts[1])
                .ok_or_else(|| ApiError::validation("invalid GitHub owner"))?;
            let repo = validate_repo_segment(parts[2])
                .ok_or_else(|| ApiError::validation("invalid GitHub repository"))?;
            let mut git_ref = None;
            let mut subpath = None;
            if parts.len() >= 5 && (parts[3] == "tree" || parts[3] == "blob") {
                git_ref = Some(parts[4].to_string());
                if parts.len() > 5 {
                    let mut rest = parts[5..].join("/");
                    if parts[3] == "blob" && rest.to_ascii_lowercase().ends_with("/skill.md") {
                        rest = rest[..rest.len() - "/skill.md".len()].to_string();
                    } else if parts[3] == "blob" && rest.eq_ignore_ascii_case("skill.md") {
                        rest.clear();
                    }
                    if !rest.is_empty() {
                        subpath = Some(rest);
                    }
                }
            }
            return Ok(ParsedSkillSource::GitHubRepo {
                owner,
                repo,
                git_ref,
                subpath,
                skill_hint,
            });
        }
        return Ok(ParsedSkillSource::RawMarkdownUrl {
            url: main_clean,
            skill_hint,
        });
    }

    // 4. skills.sh/<owner>/<repo> shorthand without scheme
    let stripped = main_clean
        .strip_prefix("skills.sh/")
        .unwrap_or(main_clean.as_str())
        .trim_matches('/');
    let parts: Vec<&str> = stripped.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        let owner = validate_repo_segment(parts[0])
            .ok_or_else(|| ApiError::validation("invalid owner in owner/repo skill source"))?;
        let repo = validate_repo_segment(parts[1])
            .ok_or_else(|| ApiError::validation("invalid repository in owner/repo skill source"))?;
        let subpath = if parts.len() > 2 {
            Some(parts[2..].join("/"))
        } else {
            None
        };
        return Ok(ParsedSkillSource::GitHubRepo {
            owner,
            repo,
            git_ref: None,
            subpath,
            skill_hint,
        });
    }

    Err(ApiError::validation(
        "unsupported skill source: pass GitHub owner/repo, GitHub URL, raw SKILL.md URL, `npx skills add owner/repo`, or local folder path",
    ))
}

fn sanitize_zip_entry_rel(raw: &str) -> Option<String> {
    let norm = raw.trim().replace('\\', "/");
    if norm.is_empty() || norm.starts_with('/') || norm.contains('\0') || norm.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for comp in Path::new(&norm).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case(".git") {
                    return None;
                }
                parts.push(s);
            }
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub fn extract_skills_from_zip_bytes(
    zip_bytes: &[u8],
    subpath_hint: Option<&str>,
    fallback_repo_name: &str,
) -> Result<Vec<ExtractedSkillBundle>, ApiError> {
    if zip_bytes.len() > MAX_ARCHIVE_DOWNLOAD_BYTES {
        return Err(ApiError::validation("archive exceeds 15 MiB limit"));
    }
    let reader = Cursor::new(zip_bytes);
    let mut archive = ZipArchive::new(reader)
        .map_err(|err| ApiError::validation(format!("invalid zip archive: {err}")))?;

    let mut raw_files: Vec<(String, Vec<u8>)> = Vec::new();
    let max_entries = archive.len().min(2000);
    for i in 0..max_entries {
        let mut entry = archive
            .by_index(i)
            .map_err(|err| ApiError::validation(format!("zip entry error: {err}")))?;
        if entry.is_symlink() || !entry.is_file() {
            continue;
        }
        // Block Unix symlinks inside zip archives
        if entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170000) == 0o120000)
        {
            continue;
        }
        if entry.size() > MAX_SINGLE_FILE_BYTES as u64 {
            continue;
        }
        let Some(clean) = sanitize_zip_entry_rel(entry.name()) else {
            continue;
        };
        let mut buf = Vec::new();
        let mut limited = (&mut entry).take((MAX_SINGLE_FILE_BYTES + 1) as u64);
        if limited.read_to_end(&mut buf).is_err() || buf.len() > MAX_SINGLE_FILE_BYTES {
            continue;
        }
        raw_files.push((clean, buf));
    }

    if raw_files.is_empty() {
        return Err(ApiError::validation("archive contained no readable files"));
    }

    // Strip common single top-level wrapper folder produced by GitHub zipballs (e.g. `repo-main/`)
    let top_segments: HashSet<&str> = raw_files
        .iter()
        .filter_map(|(p, _)| p.split('/').next())
        .collect();
    let has_wrapper_dir = top_segments.len() == 1 && raw_files.iter().all(|(p, _)| p.contains('/'));
    let normalized_files: Vec<(String, Vec<u8>)> = if has_wrapper_dir {
        raw_files
            .into_iter()
            .filter_map(|(p, b)| p.split_once('/').map(|(_, rest)| (rest.to_string(), b)))
            .filter(|(p, _)| !p.is_empty())
            .collect()
    } else {
        raw_files
    };

    extract_skills_from_file_list(normalized_files, subpath_hint, fallback_repo_name)
}

fn extract_skills_from_file_list(
    files: Vec<(String, Vec<u8>)>,
    subpath_hint: Option<&str>,
    fallback_slug: &str,
) -> Result<Vec<ExtractedSkillBundle>, ApiError> {
    let clean_subpath = subpath_hint
        .map(|s| s.trim().trim_matches('/').replace('\\', "/"))
        .filter(|s| !s.is_empty());

    // Find every directory containing a SKILL.md
    let mut skill_dirs: Vec<String> = Vec::new();
    for (rel, _) in &files {
        let fname = rel.rsplit('/').next().unwrap_or(rel);
        if fname.eq_ignore_ascii_case("SKILL.md") {
            let dir = match rel.rsplit_once('/') {
                Some((parent, _)) => parent.to_string(),
                None => String::new(),
            };
            if dir
                .split('/')
                .any(|seg| seg == "node_modules" || seg == ".git" || seg == "target")
            {
                continue;
            }
            if let Some(ref sub) = clean_subpath {
                if !dir.is_empty() && dir != *sub && !dir.starts_with(&format!("{sub}/")) {
                    continue;
                }
            }
            skill_dirs.push(dir);
        }
    }
    skill_dirs.sort();
    skill_dirs.dedup();

    if skill_dirs.is_empty() {
        return Err(ApiError::validation(
            "no SKILL.md found in the selected source repository/folder",
        ));
    }

    let mut out = Vec::new();
    let mut used_slugs = HashSet::new();

    for dir in skill_dirs {
        let mut bundle_files: Vec<InstallSkillFileInput> = Vec::new();
        let mut total_bytes = 0usize;
        let mut skill_md_text = String::new();

        for (rel, bytes) in &files {
            let rel_inside = if dir.is_empty() {
                rel.as_str()
            } else if let Some(rest) = rel.strip_prefix(&format!("{dir}/")) {
                rest
            } else {
                continue;
            };
            if rel_inside.is_empty() || bundle_files.len() >= MAX_SKILL_FILES {
                continue;
            }
            // Do not mix nested sub-skills into parent root bundle
            if dir.is_empty() && rel_inside.contains('/') {
                if let Some(first_seg) = rel_inside.split('/').next() {
                    if !matches!(
                        first_seg,
                        "scripts"
                            | "references"
                            | "examples"
                            | "resources"
                            | "assets"
                            | "templates"
                    ) && files.iter().any(|(other, _)| {
                        other.eq_ignore_ascii_case(&format!("{first_seg}/SKILL.md"))
                    }) {
                        continue;
                    }
                }
            }
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > MAX_SKILL_TOTAL_BYTES {
                break;
            }
            let normalized_name = if rel_inside.eq_ignore_ascii_case("SKILL.md") {
                skill_md_text = String::from_utf8_lossy(bytes).into_owned();
                "SKILL.md".to_string()
            } else {
                rel_inside.to_string()
            };
            bundle_files.push(InstallSkillFileInput {
                rel_path: normalized_name,
                content: bytes.clone(),
            });
        }

        if skill_md_text.is_empty() {
            continue;
        }

        let dir_leaf = dir.rsplit('/').next().unwrap_or("").trim();
        let default_name = if dir_leaf.is_empty() {
            fallback_slug
        } else {
            dir_leaf
        };
        let fm = parse_skill_md_frontmatter(&skill_md_text, default_name);
        let mut candidate_slug = slugify(
            if !dir_leaf.is_empty() {
                dir_leaf
            } else if !fm.name.trim().is_empty() {
                &fm.name
            } else {
                fallback_slug
            },
            fallback_slug,
        );
        if candidate_slug.is_empty() {
            candidate_slug = "imported-skill".to_string();
        }
        if !used_slugs.insert(candidate_slug.clone()) {
            let mut idx = 2usize;
            while !used_slugs.insert(format!("{candidate_slug}-{idx}")) {
                idx += 1;
            }
            candidate_slug = format!("{candidate_slug}-{idx}");
        }

        out.push(ExtractedSkillBundle {
            slug: candidate_slug,
            name: fm.name,
            description: fm.description,
            rel_dir: if dir.is_empty() { ".".to_string() } else { dir },
            files: bundle_files,
        });
    }

    if out.is_empty() {
        return Err(ApiError::validation(
            "failed to extract any valid SKILL.md bundle",
        ));
    }
    Ok(out)
}

fn collect_local_dir_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<(String, Vec<u8>)>,
) {
    if depth > 5 || out.len() >= 1000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        if out.len() >= 1000 {
            break;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let dname = entry.file_name();
            let ds = dname.to_string_lossy();
            if ds == ".git" || ds == "node_modules" || ds == "target" {
                continue;
            }
            collect_local_dir_files(root, &path, depth + 1, out);
        } else if meta.is_file() && meta.len() <= MAX_SINGLE_FILE_BYTES as u64 {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Some(clean) = sanitize_zip_entry_rel(&rel.to_string_lossy()) else {
                continue;
            };
            if let Ok(bytes) = std::fs::read(&path) {
                out.push((clean, bytes));
            }
        }
    }
}

fn read_local_skill_dir(
    root: &Path,
    subpath_hint: Option<&str>,
) -> Result<Vec<ExtractedSkillBundle>, ApiError> {
    if !root.is_dir() {
        return Err(ApiError::not_found(format!(
            "local skill folder '{}' not found",
            strip_verbatim_prefix(root)
        )));
    }
    if std::fs::symlink_metadata(root).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(ApiError::validation(
            "local skill folder cannot be a symlink",
        ));
    }

    let mut files = Vec::new();
    collect_local_dir_files(root, root, 0, &mut files);

    let fallback = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("local-skill");
    extract_skills_from_file_list(files, subpath_hint, fallback)
}

fn url_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub async fn search_github_skills(
    state: &AppState,
    raw_query: &str,
) -> Result<SkillSearchResponseDto, ApiError> {
    let q = raw_query.trim().to_string();
    let token_opt = state
        .run_core(|core| core.get_github_token_internal())
        .await
        .ok()
        .flatten();

    let mut curated_items: Vec<SkillSearchItemDto> = CURATED_SKILL_REPOS
        .iter()
        .filter(|(repo, desc, _)| {
            if q.is_empty() {
                return true;
            }
            let ql = q.to_ascii_lowercase();
            repo.to_ascii_lowercase().contains(&ql) || desc.to_ascii_lowercase().contains(&ql)
        })
        .map(|(repo, desc, inst)| SkillSearchItemDto {
            id: format!("curated:{repo}"),
            name: (*repo).to_string(),
            owner_repo: (*repo).to_string(),
            description: (*desc).to_string(),
            stars: 0,
            url: format!("https://github.com/{repo}"),
            install_source: (*inst).to_string(),
            curated: true,
        })
        .collect();

    if q.is_empty() {
        return Ok(SkillSearchResponseDto {
            query: q,
            items: curated_items,
            from_cache_or_curated: true,
        });
    }

    let search_q = format!("{q} skill OR SKILL.md");
    let path_q = format!(
        "/search/repositories?q={}&sort=stars&order=desc&per_page=15",
        url_encode_query(&search_q)
    );

    if let Ok((status, body)) = state
        .github_client
        .search_api_json(token_opt.as_deref(), &path_q)
        .await
    {
        if status.is_success() {
            if let Ok(json) = serde_json::from_slice::<Value>(&body) {
                if let Some(items) = json.get("items").and_then(Value::as_array) {
                    let mut seen: HashSet<String> = curated_items
                        .iter()
                        .map(|i| i.owner_repo.to_ascii_lowercase())
                        .collect();
                    let mut out = curated_items;
                    for item in items {
                        let Some(full_name) = item.get("full_name").and_then(Value::as_str) else {
                            continue;
                        };
                        if !seen.insert(full_name.to_ascii_lowercase()) {
                            continue;
                        }
                        let desc = item
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let stars = item
                            .get("stargazers_count")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let html_url = item
                            .get("html_url")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        out.push(SkillSearchItemDto {
                            id: format!("gh:{full_name}"),
                            name: full_name.to_string(),
                            owner_repo: full_name.to_string(),
                            description: desc,
                            stars,
                            url: html_url,
                            install_source: full_name.to_string(),
                            curated: false,
                        });
                    }
                    return Ok(SkillSearchResponseDto {
                        query: q,
                        items: out,
                        from_cache_or_curated: false,
                    });
                }
            }
        }
    }

    if curated_items.is_empty() {
        curated_items = CURATED_SKILL_REPOS
            .iter()
            .map(|(repo, desc, inst)| SkillSearchItemDto {
                id: format!("curated:{repo}"),
                name: (*repo).to_string(),
                owner_repo: (*repo).to_string(),
                description: (*desc).to_string(),
                stars: 0,
                url: format!("https://github.com/{repo}"),
                install_source: (*inst).to_string(),
                curated: true,
            })
            .collect();
    }

    Ok(SkillSearchResponseDto {
        query: q,
        items: curated_items,
        from_cache_or_curated: true,
    })
}

async fn resolve_and_extract_bundles(
    state: &AppState,
    raw_source: &str,
) -> Result<
    (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Vec<ExtractedSkillBundle>,
    ),
    ApiError,
> {
    let parsed = parse_install_source(raw_source)?;
    let token_opt = state
        .run_core(|core| core.get_github_token_internal())
        .await
        .ok()
        .flatten();

    match parsed {
        ParsedSkillSource::LocalDir { path, skill_hint } => {
            let bundles = read_local_skill_dir(&path, skill_hint.as_deref())?;
            Ok((
                "local".to_string(),
                strip_verbatim_prefix(&path),
                None,
                None,
                skill_hint,
                bundles,
            ))
        }
        ParsedSkillSource::RawMarkdownUrl { url, skill_hint } => {
            let (status, body) = state
                .github_client
                .fetch_url_bytes(
                    &url,
                    token_opt.as_deref(),
                    "text/plain, text/markdown, */*",
                    MAX_SINGLE_FILE_BYTES,
                )
                .await?;
            if !status.is_success() {
                return Err(ApiError::validation(format!(
                    "failed to fetch SKILL.md from URL (HTTP {})",
                    status.as_u16()
                )));
            }
            let text = String::from_utf8_lossy(&body).into_owned();
            let raw_hint = skill_hint
                .clone()
                .or_else(|| {
                    url.trim_end_matches('/')
                        .rsplit('/')
                        .nth(1)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "imported-skill".to_string());
            let fm = parse_skill_md_frontmatter(&text, &raw_hint);
            let slug = slugify(&fm.name, &raw_hint);
            let bundle = ExtractedSkillBundle {
                slug: slug.clone(),
                name: fm.name,
                description: fm.description,
                rel_dir: ".".to_string(),
                files: vec![InstallSkillFileInput {
                    rel_path: "SKILL.md".to_string(),
                    content: body.to_vec(),
                }],
            };
            Ok((
                "url".to_string(),
                url.clone(),
                None,
                Some(url),
                Some(slug),
                vec![bundle],
            ))
        }
        ParsedSkillSource::GitHubRepo {
            owner,
            repo,
            git_ref,
            subpath,
            skill_hint,
        } => {
            let owner_repo = format!("{owner}/{repo}");
            let zip_url = match git_ref.as_deref() {
                Some(r) if !r.trim().is_empty() => format!(
                    "https://api.github.com/repos/{owner}/{repo}/zipball/{}",
                    url_encode_query(r)
                ),
                _ => format!("https://api.github.com/repos/{owner}/{repo}/zipball"),
            };
            let (status, bytes) = state
                .github_client
                .fetch_url_bytes(
                    &zip_url,
                    token_opt.as_deref(),
                    "application/vnd.github+json",
                    MAX_ARCHIVE_DOWNLOAD_BYTES,
                )
                .await?;
            if !status.is_success() {
                return Err(ApiError::validation(format!(
                    "failed to download GitHub archive for '{owner_repo}' (HTTP {})",
                    status.as_u16()
                )));
            }
            let effective_hint = subpath.as_deref().or(skill_hint.as_deref());
            let mut bundles = extract_skills_from_zip_bytes(&bytes, effective_hint, &repo)?;
            if bundles.len() > 1 {
                if let Some(ref hint) = skill_hint {
                    let hl = hint.trim().to_ascii_lowercase();
                    bundles.sort_by_key(|b| {
                        !(b.slug.eq_ignore_ascii_case(&hl) || b.name.eq_ignore_ascii_case(&hl))
                    });
                }
            }
            Ok((
                "github".to_string(),
                owner_repo.clone(),
                Some(owner_repo.clone()),
                Some(format!("https://github.com/{owner_repo}")),
                skill_hint,
                bundles,
            ))
        }
    }
}

pub async fn preview_skill_source(
    state: &AppState,
    req: PreviewSkillInstallRequest,
) -> Result<PreviewSkillInstallResponse, ApiError> {
    let (source_type, source_label, source_repo, source_url, hint, bundles) =
        resolve_and_extract_bundles(state, &req.source).await?;

    let recommended_slug = hint
        .as_deref()
        .and_then(|h| {
            let hl = h.trim().to_ascii_lowercase();
            bundles
                .iter()
                .find(|b| b.slug == hl || b.name.to_ascii_lowercase() == hl)
                .map(|b| b.slug.clone())
        })
        .or_else(|| bundles.first().map(|b| b.slug.clone()));

    let skills = bundles
        .into_iter()
        .map(|b| {
            let total_bytes = b.files.iter().map(|f| f.content.len()).sum();
            let file_count = b.files.len();
            let file_paths: Vec<String> = b.files.iter().map(|f| f.rel_path.clone()).collect();
            let skill_md_preview = b
                .files
                .iter()
                .find(|f| f.rel_path.eq_ignore_ascii_case("SKILL.md"))
                .map(|f| {
                    String::from_utf8_lossy(&f.content)
                        .chars()
                        .take(1200)
                        .collect()
                })
                .unwrap_or_default();
            SkillInstallCandidateDto {
                slug: b.slug,
                name: b.name,
                description: b.description,
                rel_dir: b.rel_dir,
                file_count,
                total_bytes,
                file_paths,
                skill_md_preview,
            }
        })
        .collect();

    Ok(PreviewSkillInstallResponse {
        source_type,
        source_label,
        source_repo,
        source_url,
        recommended_slug,
        skills,
    })
}

pub async fn install_skill_from_source(
    state: &AppState,
    req: ExecuteSkillInstallRequest,
) -> Result<InstallSkillBundleResponse, ApiError> {
    let (_source_type, source_label, source_repo, source_url, hint, bundles) =
        resolve_and_extract_bundles(state, &req.source).await?;

    let chosen_key = req
        .skill_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(hint.as_deref());

    let selected = if let Some(key) = chosen_key {
        let kl = key.to_ascii_lowercase();
        bundles
            .into_iter()
            .find(|b| b.slug == kl || b.name.to_ascii_lowercase() == kl)
            .ok_or_else(|| {
                ApiError::not_found(format!("skill '{key}' not found in source bundle"))
            })?
    } else if bundles.len() == 1 {
        bundles.into_iter().next().unwrap()
    } else {
        let names: Vec<String> = bundles.iter().map(|b| b.slug.clone()).collect();
        return Err(ApiError::validation(format!(
            "multiple skills found in repository ({}): specify `skill_slug` to select one",
            names.join(", ")
        )));
    };

    let bundle_req = InstallSkillBundleRequest {
        slug: selected.slug,
        source_label,
        source_repo,
        source_url,
        target_clients: req.target_clients,
        target_project_ids: req.target_project_ids,
        files: selected.files,
    };

    let resp = state
        .run_core(move |core| core.install_skill_bundle(bundle_req))
        .await?;
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn parse_install_source_handles_cli_github_skills_sh_url_and_local() {
        assert_eq!(
            parse_install_source(
                "npx skills add vercel-labs/agent-skills --skill web-design-guidelines"
            )
            .unwrap(),
            ParsedSkillSource::GitHubRepo {
                owner: "vercel-labs".to_string(),
                repo: "agent-skills".to_string(),
                git_ref: None,
                subpath: None,
                skill_hint: Some("web-design-guidelines".to_string()),
            }
        );

        assert_eq!(
            parse_install_source("https://skills.sh/anthropics/skills/pdf").unwrap(),
            ParsedSkillSource::GitHubRepo {
                owner: "anthropics".to_string(),
                repo: "skills".to_string(),
                git_ref: None,
                subpath: None,
                skill_hint: Some("pdf".to_string()),
            }
        );

        assert_eq!(
            parse_install_source(
                "https://raw.githubusercontent.com/org/repo/main/skills/lint/SKILL.md"
            )
            .unwrap(),
            ParsedSkillSource::RawMarkdownUrl {
                url: "https://raw.githubusercontent.com/org/repo/main/skills/lint/SKILL.md"
                    .to_string(),
                skill_hint: None,
            }
        );

        let tmp = TempDir::new().unwrap();
        let parsed_local = parse_install_source(tmp.path().to_str().unwrap()).unwrap();
        assert!(matches!(parsed_local, ParsedSkillSource::LocalDir { .. }));
    }

    #[test]
    fn extract_skills_from_zip_bytes_discovers_skills_and_rejects_traversal_and_symlinks() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let reg = SimpleFileOptions::default();
            zw.start_file("repo-main/skills/alpha/SKILL.md", reg)
                .unwrap();
            zw.write_all(b"---\nname: Alpha Skill\ndescription: Does alpha\n---\n# Alpha")
                .unwrap();
            zw.start_file("repo-main/skills/alpha/notes.txt", reg)
                .unwrap();
            zw.write_all(b"extra helper").unwrap();

            // Traversal and Unix symlink entries must be skipped safely
            zw.start_file("../../etc/passwd", reg).unwrap();
            zw.write_all(b"evil").unwrap();

            zw.add_symlink(
                "repo-main/skills/alpha/escape_link",
                "/etc/shadow",
                SimpleFileOptions::default(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let bytes = cursor.into_inner();
        let bundles = extract_skills_from_zip_bytes(&bytes, None, "fallback").unwrap();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].name, "Alpha Skill");
        let paths: Vec<&str> = bundles[0]
            .files
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect();
        assert!(paths.contains(&"SKILL.md"));
        assert!(paths.contains(&"notes.txt"));
        assert!(!paths
            .iter()
            .any(|p| p.contains("escape_link") || p.contains("passwd")));
    }
}
