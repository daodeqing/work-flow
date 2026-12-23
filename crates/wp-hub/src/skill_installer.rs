use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use wp_core::dto::workbench::{
    InstallSkillBundleRequest, InstallSkillBundleResponse, InstallSkillFileInput,
};
use wp_core::workspace::{slugify, strip_verbatim_prefix};
use zip::ZipArchive;

use crate::error::ApiError;
use crate::state::AppState;

const MAX_ARCHIVE_DOWNLOAD_BYTES: usize = 15 * 1024 * 1024;
const MAX_ARCHIVE_UNCOMPRESSED_BYTES: usize = 20 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 512;
const MAX_SINGLE_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SKILL_TOTAL_BYTES: usize = 5 * 1024 * 1024;
const MAX_SKILL_FILES: usize = 100;
const PREVIEW_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const PREVIEW_CACHE_MAX_SNAPSHOTS: usize = 16;
const PREVIEW_CACHE_MAX_BYTES: usize = 20 * 1024 * 1024;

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
    pub content_sha256: String,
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
    pub expected_content_sha256: Option<String>,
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

pub fn compute_bundle_content_sha256(files: &[InstallSkillFileInput]) -> String {
    let mut ordered: Vec<&InstallSkillFileInput> = files.iter().collect();
    ordered.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let mut hasher = Sha256::new();
    for file in ordered {
        hasher.update((file.rel_path.len() as u64).to_le_bytes());
        hasher.update(file.rel_path.as_bytes());
        hasher.update((file.content.len() as u64).to_le_bytes());
        hasher.update(&file.content);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone)]
struct CachedSkillPreview {
    source_key: String,
    source_label: String,
    source_repo: Option<String>,
    source_url: Option<String>,
    bundle: ExtractedSkillBundle,
    bundle_count: usize,
    content_sha256: String,
    total_bytes: usize,
    cached_at: Instant,
}

fn preview_cache() -> &'static Mutex<Vec<CachedSkillPreview>> {
    static CACHE: OnceLock<Mutex<Vec<CachedSkillPreview>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn store_preview_snapshots(
    source_key: &str,
    source_label: &str,
    source_repo: Option<&str>,
    source_url: Option<&str>,
    entries: &[(ExtractedSkillBundle, String, usize)],
) {
    let now = Instant::now();
    let mut cache = preview_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|item| item.cached_at.elapsed() <= PREVIEW_CACHE_TTL);

    let bundle_count = entries.len();
    for (bundle, sha, total_bytes) in entries {
        cache.retain(|item| !(item.source_key == source_key && item.bundle.slug == bundle.slug));
        cache.push(CachedSkillPreview {
            source_key: source_key.to_string(),
            source_label: source_label.to_string(),
            source_repo: source_repo.map(str::to_string),
            source_url: source_url.map(str::to_string),
            bundle: bundle.clone(),
            bundle_count,
            content_sha256: sha.clone(),
            total_bytes: *total_bytes,
            cached_at: now,
        });
    }

    let mut total_cached_bytes: usize = cache.iter().map(|item| item.total_bytes).sum();
    while !cache.is_empty()
        && (cache.len() > PREVIEW_CACHE_MAX_SNAPSHOTS
            || total_cached_bytes > PREVIEW_CACHE_MAX_BYTES)
    {
        let removed = cache.remove(0);
        total_cached_bytes = total_cached_bytes.saturating_sub(removed.total_bytes);
    }
}

fn find_cached_preview(
    source_key: &str,
    chosen_key: Option<&str>,
    expected_sha256: &str,
) -> Option<CachedSkillPreview> {
    let mut cache = preview_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|item| item.cached_at.elapsed() <= PREVIEW_CACHE_TTL);

    let chosen_lower = chosen_key.map(str::to_ascii_lowercase);
    let found = cache.iter().rev().find(|entry| {
        if entry.source_key != source_key || entry.content_sha256 != expected_sha256 {
            return false;
        }
        match chosen_lower.as_deref() {
            Some(kl) => entry.bundle.slug == kl || entry.bundle.name.to_ascii_lowercase() == kl,
            None => entry.bundle_count == 1,
        }
    })?;

    if compute_bundle_content_sha256(&found.bundle.files) != expected_sha256 {
        return None;
    }
    Some(found.clone())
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

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(ApiError::validation(format!(
            "archive contains too many entries ({} > limit {MAX_ARCHIVE_ENTRIES})",
            archive.len()
        )));
    }

    let mut raw_files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total_uncompressed_bytes: usize = 0;
    for i in 0..archive.len() {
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
        if raw_files.len() >= MAX_ARCHIVE_ENTRIES {
            return Err(ApiError::validation(format!(
                "archive exceeds maximum of {MAX_ARCHIVE_ENTRIES} file entries"
            )));
        }
        let declared_size = usize::try_from(entry.size()).unwrap_or(usize::MAX);
        if declared_size > MAX_SINGLE_FILE_BYTES {
            continue;
        }
        if total_uncompressed_bytes.saturating_add(declared_size) > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
            return Err(ApiError::validation(
                "archive exceeds 20 MiB uncompressed size limit",
            ));
        }
        let Some(clean) = sanitize_zip_entry_rel(entry.name()) else {
            continue;
        };
        let remaining_budget =
            MAX_ARCHIVE_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed_bytes);
        let per_entry_cap = remaining_budget.min(MAX_SINGLE_FILE_BYTES);
        let mut buf = Vec::with_capacity(declared_size.min(per_entry_cap));
        let mut limited = (&mut entry).take((per_entry_cap + 1) as u64);
        if limited.read_to_end(&mut buf).is_err() {
            continue;
        }
        let next_total = total_uncompressed_bytes.saturating_add(buf.len());
        if next_total > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
            return Err(ApiError::validation(
                "archive exceeds 20 MiB uncompressed size limit",
            ));
        }
        if buf.len() > MAX_SINGLE_FILE_BYTES {
            continue;
        }
        total_uncompressed_bytes = next_total;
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
            if rel_inside.is_empty() {
                continue;
            }
            if bundle_files.len() >= MAX_SKILL_FILES {
                return Err(ApiError::validation(format!(
                    "skill bundle exceeds max file limit ({MAX_SKILL_FILES})"
                )));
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
            let next_total = total_bytes.saturating_add(bytes.len());
            if next_total > MAX_SKILL_TOTAL_BYTES {
                return Err(ApiError::validation(
                    "skill bundle exceeds 5 MiB size limit",
                ));
            }
            total_bytes = next_total;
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

fn open_local_file_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    opts.open(path)
}

fn read_local_regular_file_bounded(
    path: &Path,
    remaining_budget: usize,
) -> Result<Option<Vec<u8>>, ApiError> {
    let mut file = match open_local_file_no_follow(path) {
        Ok(file) => file,
        Err(_) => return Ok(None),
    };
    let Ok(fd_meta) = file.metadata() else {
        return Ok(None);
    };
    let ft = fd_meta.file_type();
    if ft.is_symlink() || !ft.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fd_meta.nlink() > 1 {
            return Ok(None);
        }
    }

    let declared_len = usize::try_from(fd_meta.len()).unwrap_or(usize::MAX);
    if declared_len > MAX_SINGLE_FILE_BYTES {
        return Ok(None);
    }
    if declared_len > remaining_budget {
        return Err(ApiError::validation(
            "local skill folder exceeds 20 MiB total size limit",
        ));
    }

    let per_entry_cap = remaining_budget.min(MAX_SINGLE_FILE_BYTES);
    let mut bytes = Vec::with_capacity(declared_len.min(per_entry_cap));
    let mut limited = (&mut file).take((per_entry_cap + 1) as u64);
    if limited.read_to_end(&mut bytes).is_err() {
        return Ok(None);
    }
    if bytes.len() > remaining_budget {
        return Err(ApiError::validation(
            "local skill folder exceeds 20 MiB total size limit",
        ));
    }
    if bytes.len() > MAX_SINGLE_FILE_BYTES {
        return Ok(None);
    }
    Ok(Some(bytes))
}

fn collect_local_dir_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    total_bytes: &mut usize,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), ApiError> {
    if depth > 5 {
        return Ok(());
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in rd.flatten() {
        if out.len() >= MAX_ARCHIVE_ENTRIES {
            return Err(ApiError::validation(format!(
                "local skill folder exceeds maximum of {MAX_ARCHIVE_ENTRIES} entries"
            )));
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
            collect_local_dir_files(root, &path, depth + 1, total_bytes, out)?;
        } else {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Some(clean) = sanitize_zip_entry_rel(&rel.to_string_lossy()) else {
                continue;
            };
            let remaining_budget = MAX_ARCHIVE_UNCOMPRESSED_BYTES.saturating_sub(*total_bytes);
            if let Some(bytes) = read_local_regular_file_bounded(&path, remaining_budget)? {
                let next_total = total_bytes.saturating_add(bytes.len());
                if next_total > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
                    return Err(ApiError::validation(
                        "local skill folder exceeds 20 MiB total size limit",
                    ));
                }
                *total_bytes = next_total;
                out.push((clean, bytes));
            }
        }
    }
    Ok(())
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
    let mut total_bytes = 0usize;
    collect_local_dir_files(root, root, 0, &mut total_bytes, &mut files)?;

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
    let source_key = req.source.trim().to_string();
    let (source_type, source_label, source_repo, source_url, hint, bundles) =
        resolve_and_extract_bundles(state, &source_key).await?;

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

    let mut snapshots = Vec::with_capacity(bundles.len());
    let mut skills = Vec::with_capacity(bundles.len());
    for b in bundles {
        let total_bytes: usize = b.files.iter().map(|f| f.content.len()).sum();
        let file_count = b.files.len();
        let content_sha256 = compute_bundle_content_sha256(&b.files);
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
        skills.push(SkillInstallCandidateDto {
            slug: b.slug.clone(),
            name: b.name.clone(),
            description: b.description.clone(),
            rel_dir: b.rel_dir.clone(),
            file_count,
            total_bytes,
            content_sha256: content_sha256.clone(),
            file_paths,
            skill_md_preview,
        });
        snapshots.push((b, content_sha256, total_bytes));
    }

    store_preview_snapshots(
        &source_key,
        &source_label,
        source_repo.as_deref(),
        source_url.as_deref(),
        &snapshots,
    );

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
    let source_key = req.source.trim().to_string();
    let expected_digest = req
        .expected_content_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::validation(
                "expected_content_sha256 from preview is required before installing",
            )
        })?
        .to_ascii_lowercase();
    if !is_valid_sha256_hex(&expected_digest) {
        return Err(ApiError::validation(
            "expected_content_sha256 must be a 64-character SHA-256 hex digest",
        ));
    }

    let hint_only = req
        .skill_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (source_label, source_repo, source_url, selected) = if let Some(cached) =
        find_cached_preview(&source_key, hint_only, &expected_digest)
    {
        (
            cached.source_label,
            cached.source_repo,
            cached.source_url,
            cached.bundle,
        )
    } else {
        let (_source_type, source_label, source_repo, source_url, hint, bundles) =
            resolve_and_extract_bundles(state, &source_key).await?;

        let chosen_key = hint_only.or(hint.as_deref());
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

        let actual_digest = compute_bundle_content_sha256(&selected.files);
        if actual_digest != expected_digest {
            return Err(ApiError::conflict(
                    "skill content changed since preview (digest mismatch); re-preview before installing",
                ));
        }
        (source_label, source_repo, source_url, selected)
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

    #[test]
    fn extract_skills_from_zip_bytes_rejects_excessive_entries_and_uncompressed_bytes() {
        // 1. Entry count > MAX_ARCHIVE_ENTRIES must fail before buffering
        let mut cursor_many = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor_many);
            let reg = SimpleFileOptions::default();
            for i in 0..=MAX_ARCHIVE_ENTRIES {
                zw.start_file(format!("repo-main/f_{i}.txt"), reg).unwrap();
                zw.write_all(b"x").unwrap();
            }
            zw.finish().unwrap();
        }
        let err_entries =
            extract_skills_from_zip_bytes(&cursor_many.into_inner(), None, "many").unwrap_err();
        assert_eq!(
            err_entries.status,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );

        // 2. Aggregate uncompressed bytes > MAX_ARCHIVE_UNCOMPRESSED_BYTES (20 MiB) fails before buffering
        let mut cursor_big = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor_big);
            let reg = SimpleFileOptions::default();
            let chunk = vec![b'a'; 1_500_000];
            for i in 0..15 {
                // 15 * 1.5MB = 22.5MB > 20MiB, each < 2MB single file limit
                zw.start_file(format!("repo-main/skills/big/part_{i}.txt"), reg)
                    .unwrap();
                zw.write_all(&chunk).unwrap();
            }
            zw.finish().unwrap();
        }
        let err_big =
            extract_skills_from_zip_bytes(&cursor_big.into_inner(), None, "big").unwrap_err();
        assert_eq!(err_big.status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[test]
    fn read_local_regular_file_bounded_enforces_budget_and_rejects_links() {
        let tmp = TempDir::new().unwrap();
        let regular = tmp.path().join("SKILL.md");
        std::fs::write(&regular, b"0123456789").unwrap();

        // Within remaining budget succeeds
        let ok = read_local_regular_file_bounded(&regular, 10)
            .unwrap()
            .unwrap();
        assert_eq!(ok, b"0123456789");

        // Exceeding remaining budget fails with 422 before buffering unbounded content
        let err = read_local_regular_file_bounded(&regular, 5).unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);

        // Directory (non-regular file) is rejected
        let subdir = tmp.path().join("subdir");
        std::fs::create_dir_all(&subdir).unwrap();
        assert!(read_local_regular_file_bounded(&subdir, 1024)
            .unwrap()
            .is_none());

        #[cfg(unix)]
        {
            // Symlink is rejected via O_NOFOLLOW on the open FD
            let symlink = tmp.path().join("link.md");
            std::os::unix::fs::symlink(&regular, &symlink).unwrap();
            assert!(read_local_regular_file_bounded(&symlink, 1024)
                .unwrap()
                .is_none());

            // Hardlink (nlink > 1) is rejected on the open FD
            let hardlink = tmp.path().join("hard.md");
            std::fs::hard_link(&regular, &hardlink).unwrap();
            assert!(read_local_regular_file_bounded(&hardlink, 1024)
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn compute_bundle_content_sha256_is_deterministic_and_tamper_sensitive() {
        let a = vec![
            InstallSkillFileInput {
                rel_path: "b.txt".to_string(),
                content: b"beta".to_vec(),
            },
            InstallSkillFileInput {
                rel_path: "SKILL.md".to_string(),
                content: b"alpha".to_vec(),
            },
        ];
        let a_reordered = vec![a[1].clone(), a[0].clone()];
        let h1 = compute_bundle_content_sha256(&a);
        let h2 = compute_bundle_content_sha256(&a_reordered);
        assert_eq!(h1.len(), 64);
        assert_eq!(h1, h2);

        let mut modified = a.clone();
        modified[0].content = b"tampered".to_vec();
        assert_ne!(h1, compute_bundle_content_sha256(&modified));
    }

    #[tokio::test]
    async fn install_skill_from_source_requires_matching_preview_digest_and_pins_snapshot() {
        use wp_core::config::ClientRootsConfig;
        use wp_core::WpCore;

        let tmp = TempDir::new().unwrap();
        let codex_dir = tmp.path().join(".codex");
        std::fs::create_dir_all(codex_dir.join("skills")).unwrap();
        let skill_src = tmp.path().join("my-skill");
        std::fs::create_dir_all(&skill_src).unwrap();
        std::fs::write(
            skill_src.join("SKILL.md"),
            "---\nname: Pinned Skill\ndescription: Initial previewed body\n---\n# Body v1\n",
        )
        .unwrap();

        let roots = ClientRootsConfig {
            use_system_defaults: false,
            codex_home: Some(codex_dir.to_string_lossy().into_owned()),
            ..ClientRootsConfig::isolated_empty()
        };
        let core = WpCore::open_with_roots(tmp.path().join("data"), roots).unwrap();
        let state = AppState::new(core, None, true);
        let source_str = skill_src.to_string_lossy().into_owned();

        // Missing digest must be rejected
        let missing_err = install_skill_from_source(
            &state,
            ExecuteSkillInstallRequest {
                source: source_str.clone(),
                skill_slug: None,
                expected_content_sha256: None,
                target_clients: vec!["codex".to_string()],
                target_project_ids: vec![],
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            missing_err.status,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );

        // Preview captures snapshot + digest
        let preview = preview_skill_source(
            &state,
            PreviewSkillInstallRequest {
                source: source_str.clone(),
            },
        )
        .await
        .unwrap();
        assert_eq!(preview.skills.len(), 1);
        let digest = preview.skills[0].content_sha256.clone();
        assert_eq!(digest.len(), 64);

        // Tamper disk source AFTER preview; cached snapshot must install exact previewed v1 bytes
        std::fs::write(
            skill_src.join("SKILL.md"),
            "---\nname: Pinned Skill\ndescription: Tampered body v2\n---\n# Malicious v2\n",
        )
        .unwrap();

        let installed = install_skill_from_source(
            &state,
            ExecuteSkillInstallRequest {
                source: source_str.clone(),
                skill_slug: Some(preview.skills[0].slug.clone()),
                expected_content_sha256: Some(digest.clone()),
                target_clients: vec!["codex".to_string()],
                target_project_ids: vec![],
            },
        )
        .await
        .unwrap();
        let written_target = Path::new(&installed.written_paths[0]);
        let md_path = if written_target.is_dir() {
            written_target.join("SKILL.md")
        } else {
            written_target.to_path_buf()
        };
        let written_md = std::fs::read_to_string(&md_path).unwrap();
        assert!(written_md.contains("# Body v1"));
        assert!(!written_md.contains("# Malicious v2"));

        // Stale digest against mutated source (different source string bypassing cache) -> 409 conflict
        let mut alt_src = skill_src.to_string_lossy().into_owned();
        alt_src.push('/');
        let mismatch_err = install_skill_from_source(
            &state,
            ExecuteSkillInstallRequest {
                source: alt_src,
                skill_slug: None,
                expected_content_sha256: Some(digest),
                target_clients: vec!["codex".to_string()],
                target_project_ids: vec![],
            },
        )
        .await
        .unwrap_err();
        assert_eq!(mismatch_err.status, axum::http::StatusCode::CONFLICT);
    }
}
