use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::config::ResolvedClientRoots;
use crate::dto::common::ClientSource;
use crate::dto::intelligence::{
    BatchUpdateSkillRoutingRequest, BatchUpdateSkillRoutingResponse, SkillRoutingMode,
    SkillRoutingPolicyDto,
};
use crate::dto::workbench::{ManagedSkillItemDto, SkillLocationDto, SkillScopeKind};
use crate::error::{WpError, WpResult};
use crate::skill_workbench::{
    collect_workbench_items, effective_client_user_skills_dir, parse_skill_document,
    select_preferred_location, SkillAuditFileMeta, ALLOWED_COMPANION_DIRS, PRIMARY_CLIENTS,
};
use crate::skills::{copy_dir_lossless, is_reparse_or_symlink};
use crate::workspace::{strip_verbatim_prefix, validate_slug};

const MAX_SKILL_CONTENT_BYTES: usize = 24 * 1024;
pub const MANAGED_COMMAND_MARKER: &str = "<!-- work-flow:managed-command -->";

fn is_managed_command_skill(slug: &str, dir_path: &Path) -> bool {
    let lower = slug.trim().to_ascii_lowercase();
    if lower == "wf-skill" || lower == "workflow" {
        return true;
    }
    let skill_md = dir_path.join("SKILL.md");
    std::fs::read_to_string(&skill_md)
        .map(|s| s.contains(MANAGED_COMMAND_MARKER))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetachedSkillTarget {
    pub link_path: String,
    pub target_path: String,
    pub was_symlink: bool,
    #[serde(default)]
    pub client: Option<ClientSource>,
}

#[derive(Debug, Clone)]
pub struct StoredSkillPolicy {
    pub slug: String,
    pub mode: SkillRoutingMode,
    pub name: String,
    pub description: String,
    pub source_path: String,
    pub is_symlink_source: bool,
    pub vault_path: Option<String>,
    pub detached_targets: Vec<DetachedSkillTarget>,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct RoutableSkillCandidate {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub source_dir: PathBuf,
    pub installed_clients: Vec<ClientSource>,
    pub routing_mode: SkillRoutingMode,
}

impl StoredSkillPolicy {
    pub fn to_dto(&self) -> SkillRoutingPolicyDto {
        SkillRoutingPolicyDto {
            slug: self.slug.clone(),
            mode: self.mode,
            source_path: self.source_path.clone(),
            detached_count: self.detached_targets.len(),
            updated_at: self.updated_at.clone(),
        }
    }

    pub fn effective_dir(&self) -> Option<PathBuf> {
        if let Some(ref vp) = self.vault_path {
            let p = PathBuf::from(vp);
            if p.join("SKILL.md").is_file() {
                return Some(p);
            }
        }
        let sp = self.source_path.trim();
        if !sp.is_empty() {
            let p = PathBuf::from(sp);
            if p.join("SKILL.md").is_file() {
                return Some(p);
            }
        }
        None
    }
}

pub fn load_all_routing_policies(
    conn: &Connection,
) -> WpResult<HashMap<String, StoredSkillPolicy>> {
    let mut stmt = conn.prepare(
        "SELECT slug, mode, name, description, source_path, is_symlink_source,
                vault_path, detached_targets_json, updated_at
         FROM skill_routing_policies",
    )?;
    let rows = stmt.query_map([], |r| {
        let slug: String = r.get(0)?;
        let mode_str: String = r.get(1)?;
        let is_sym: i64 = r.get(5)?;
        let detached_json: String = r.get(7)?;
        Ok((
            slug.clone(),
            StoredSkillPolicy {
                slug,
                mode: SkillRoutingMode::from_db(&mode_str),
                name: r.get(2)?,
                description: r.get(3)?,
                source_path: r.get(4)?,
                is_symlink_source: is_sym != 0,
                vault_path: r.get(6)?,
                detached_targets: serde_json::from_str(&detached_json).unwrap_or_default(),
                updated_at: r.get(8)?,
            },
        ))
    })?;
    let mut map = HashMap::new();
    for item in rows {
        let (slug, policy) = item?;
        map.insert(slug, policy);
    }
    Ok(map)
}

pub fn get_routing_policy(conn: &Connection, slug: &str) -> WpResult<Option<StoredSkillPolicy>> {
    let clean = slug.trim().to_ascii_lowercase();
    conn.query_row(
        "SELECT slug, mode, name, description, source_path, is_symlink_source,
                vault_path, detached_targets_json, updated_at
         FROM skill_routing_policies WHERE slug = ?1",
        [&clean],
        |r| {
            let mode_str: String = r.get(1)?;
            let is_sym: i64 = r.get(5)?;
            let detached_json: String = r.get(7)?;
            Ok(StoredSkillPolicy {
                slug: r.get(0)?,
                mode: SkillRoutingMode::from_db(&mode_str),
                name: r.get(2)?,
                description: r.get(3)?,
                source_path: r.get(4)?,
                is_symlink_source: is_sym != 0,
                vault_path: r.get(6)?,
                detached_targets: serde_json::from_str(&detached_json).unwrap_or_default(),
                updated_at: r.get(8)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

fn upsert_routing_policy(conn: &Connection, p: &StoredSkillPolicy) -> WpResult<()> {
    let detached_json = serde_json::to_string(&p.detached_targets)?;
    conn.execute(
        "INSERT INTO skill_routing_policies (
            slug, mode, name, description, source_path, is_symlink_source,
            vault_path, detached_targets_json, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(slug) DO UPDATE SET
            mode = excluded.mode,
            name = excluded.name,
            description = excluded.description,
            source_path = excluded.source_path,
            is_symlink_source = excluded.is_symlink_source,
            vault_path = excluded.vault_path,
            detached_targets_json = excluded.detached_targets_json,
            updated_at = excluded.updated_at",
        params![
            p.slug,
            p.mode.as_str(),
            p.name,
            p.description,
            p.source_path,
            i64::from(p.is_symlink_source),
            p.vault_path,
            detached_json,
            p.updated_at,
        ],
    )?;
    Ok(())
}

pub fn set_skill_routing_mode(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    slug: &str,
    mode: SkillRoutingMode,
) -> WpResult<SkillRoutingPolicyDto> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    validate_slug(&clean_slug)?;

    let existing = get_routing_policy(conn, &clean_slug)?;
    let now = Utc::now().to_rfc3339();

    if mode == SkillRoutingMode::Pinned {
        if let Some(mut pol) = existing {
            restore_detached_targets(&pol)?;
            pol.mode = SkillRoutingMode::Pinned;
            pol.detached_targets.clear();
            pol.updated_at = now;
            upsert_routing_policy(conn, &pol)?;
            return Ok(pol.to_dto());
        }
        // Not stored yet: verify skill exists in workbench scan
        let all_items = collect_workbench_items(data_root, roots);
        let found = all_items
            .into_iter()
            .find(|i| i.dto.slug == clean_slug)
            .ok_or_else(|| WpError::NotFound(format!("skill '{clean_slug}' not found")))?;
        let source_path = select_preferred_location(&found.raw_locations, None)
            .map(|l| l.display_path.clone())
            .unwrap_or_default();
        let pol = StoredSkillPolicy {
            slug: clean_slug,
            mode: SkillRoutingMode::Pinned,
            name: found.dto.name,
            description: found.dto.description,
            source_path,
            is_symlink_source: false,
            vault_path: None,
            detached_targets: Vec::new(),
            updated_at: now,
        };
        upsert_routing_policy(conn, &pol)?;
        return Ok(pol.to_dto());
    }

    // Offloading to Routed or Disabled
    let all_items = collect_workbench_items(data_root, roots);
    let found_opt = all_items.into_iter().find(|i| i.dto.slug == clean_slug);

    if let Some(ref found) = found_opt {
        if found.dto.readonly {
            return Err(WpError::Validation(format!(
                "skill '{clean_slug}' is read-only (built-in or plugin) and cannot be detached"
            )));
        }
    }

    if found_opt.is_none() && existing.is_none() {
        return Err(WpError::NotFound(format!("skill '{clean_slug}' not found")));
    }

    let mut name = found_opt
        .as_ref()
        .map(|f| f.dto.name.clone())
        .or_else(|| existing.as_ref().map(|e| e.name.clone()))
        .unwrap_or_else(|| clean_slug.clone());
    let mut description = found_opt
        .as_ref()
        .map(|f| f.dto.description.clone())
        .or_else(|| existing.as_ref().map(|e| e.description.clone()))
        .unwrap_or_default();
    let mut source_path = existing
        .as_ref()
        .map(|e| e.source_path.clone())
        .unwrap_or_default();
    let mut is_symlink_source = existing.as_ref().is_some_and(|e| e.is_symlink_source);
    let mut vault_path = existing.as_ref().and_then(|e| e.vault_path.clone());
    let mut detached_targets = existing
        .as_ref()
        .map(|e| e.detached_targets.clone())
        .unwrap_or_default();

    // Collect every writable path on disk where this skill lives (including ~/.agents/skills)
    let mut candidate_paths: Vec<(Option<ClientSource>, PathBuf)> = Vec::new();
    let mut seen_link_keys = HashSet::new();

    if let Some(ref found) = found_opt {
        for loc in &found.raw_locations {
            if loc.readonly
                || matches!(
                    loc.scope,
                    SkillScopeKind::Builtin | SkillScopeKind::Plugin | SkillScopeKind::Ssot
                )
            {
                continue;
            }
            let key = strip_verbatim_prefix(&loc.dir_path);
            if seen_link_keys.insert(key) {
                candidate_paths.push((Some(loc.client), loc.dir_path.clone()));
            }
        }
    }

    for cs in PRIMARY_CLIENTS {
        if let Ok(dir) = effective_client_user_skills_dir(data_root, roots, cs) {
            let p = dir.join(&clean_slug);
            let key = strip_verbatim_prefix(&p);
            if std::fs::symlink_metadata(&p).is_ok() && seen_link_keys.insert(key) {
                candidate_paths.push((Some(cs), p));
            }
        }
    }
    if let Some(ref agents_dir) = roots.agents_skills_dir {
        let p = agents_dir.join(&clean_slug);
        let key = strip_verbatim_prefix(&p);
        if std::fs::symlink_metadata(&p).is_ok() && seen_link_keys.insert(key) {
            candidate_paths.push((Some(ClientSource::Codex), p));
        }
    }

    let vault_dir = data_root
        .join("ssot")
        .join("skills-vault")
        .join(&clean_slug);
    let mut known_links: HashSet<String> = detached_targets
        .iter()
        .map(|d| d.link_path.clone())
        .collect();

    for (client_opt, dir_path) in candidate_paths {
        let Ok(smeta) = std::fs::symlink_metadata(&dir_path) else {
            continue;
        };
        let link_str = strip_verbatim_prefix(&dir_path);

        if is_reparse_or_symlink(&smeta) {
            let resolved_target = resolve_symlink_target(&dir_path);
            let target_str = strip_verbatim_prefix(&resolved_target);
            if source_path.is_empty() && resolved_target.join("SKILL.md").is_file() {
                source_path = target_str.clone();
                is_symlink_source = true;
            }
            // Refresh metadata from target before detaching symlink
            if let Ok((Some(fm_name), fm_desc, _, _, _)) =
                parse_skill_document(&resolved_target.join("SKILL.md"))
            {
                if !fm_name.trim().is_empty() {
                    name = fm_name;
                }
                if !fm_desc.trim().is_empty() {
                    description = fm_desc;
                }
            }
            remove_symlink_only(&dir_path)?;
            if known_links.insert(link_str.clone()) {
                detached_targets.push(DetachedSkillTarget {
                    link_path: link_str,
                    target_path: target_str,
                    was_symlink: true,
                    client: client_opt,
                });
            }
        } else if smeta.is_dir() {
            if !vault_dir.join("SKILL.md").is_file() {
                if let Some(parent) = vault_dir.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut ancestors = HashSet::new();
                copy_dir_lossless(&dir_path, &vault_dir, &mut ancestors)?;
            }
            let vault_str = strip_verbatim_prefix(&vault_dir);
            if vault_path.is_none() {
                vault_path = Some(vault_str.clone());
            }
            if source_path.is_empty() {
                source_path = vault_str.clone();
            }
            if let Ok((Some(fm_name), fm_desc, _, _, _)) =
                parse_skill_document(&vault_dir.join("SKILL.md"))
            {
                if !fm_name.trim().is_empty() {
                    name = fm_name;
                }
                if !fm_desc.trim().is_empty() {
                    description = fm_desc;
                }
            }
            std::fs::remove_dir_all(&dir_path)?;
            if known_links.insert(link_str.clone()) {
                detached_targets.push(DetachedSkillTarget {
                    link_path: link_str,
                    target_path: vault_str,
                    was_symlink: false,
                    client: client_opt,
                });
            }
        }
    }

    let pol = StoredSkillPolicy {
        slug: clean_slug,
        mode,
        name,
        description,
        source_path,
        is_symlink_source,
        vault_path,
        detached_targets,
        updated_at: now,
    };
    upsert_routing_policy(conn, &pol)?;
    Ok(pol.to_dto())
}

pub fn batch_set_skill_routing_mode(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: BatchUpdateSkillRoutingRequest,
) -> WpResult<BatchUpdateSkillRoutingResponse> {
    let mut updated = Vec::new();
    let mut failed = Vec::new();
    let mut seen = HashSet::new();
    for raw_slug in req.slugs {
        let slug = raw_slug.trim().to_ascii_lowercase();
        if slug.is_empty() || !seen.insert(slug.clone()) {
            continue;
        }
        match set_skill_routing_mode(conn, data_root, roots, &slug, req.mode) {
            Ok(dto) => updated.push(dto),
            Err(err) => failed.push(format!("{slug}: {err}")),
        }
    }
    Ok(BatchUpdateSkillRoutingResponse { updated, failed })
}

fn resolve_symlink_target(link_path: &Path) -> PathBuf {
    if let Ok(raw_target) = std::fs::read_link(link_path) {
        let combined = if raw_target.is_relative() {
            link_path
                .parent()
                .map(|p| p.join(&raw_target))
                .unwrap_or(raw_target)
        } else {
            raw_target
        };
        std::fs::canonicalize(&combined).unwrap_or(combined)
    } else {
        std::fs::canonicalize(link_path).unwrap_or_else(|_| link_path.to_path_buf())
    }
}

fn remove_symlink_only(path: &Path) -> WpResult<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) => {
            #[cfg(windows)]
            {
                if std::fs::remove_dir(path).is_ok() {
                    return Ok(());
                }
            }
            Err(WpError::Io(format!(
                "failed to remove skill symlink '{}': {err}",
                path.display()
            )))
        }
    }
}

fn restore_detached_targets(pol: &StoredSkillPolicy) -> WpResult<()> {
    for target in &pol.detached_targets {
        let link = Path::new(&target.link_path);
        if std::fs::symlink_metadata(link).is_ok() {
            continue;
        }
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let src_dir =
            if !target.target_path.trim().is_empty() && Path::new(&target.target_path).exists() {
                Some(PathBuf::from(&target.target_path))
            } else {
                pol.effective_dir()
            };
        let Some(src) = src_dir else {
            continue;
        };

        if target.was_symlink {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&src, link).map_err(|err| {
                    WpError::Io(format!(
                        "failed to restore skill symlink '{}' -> '{}': {err}",
                        link.display(),
                        src.display()
                    ))
                })?;
            }
            #[cfg(not(unix))]
            {
                let mut ancestors = HashSet::new();
                copy_dir_lossless(&src, link, &mut ancestors)?;
            }
        } else {
            let mut ancestors = HashSet::new();
            copy_dir_lossless(&src, link, &mut ancestors)?;
        }
    }
    Ok(())
}

pub(crate) fn read_routed_skill_audit_meta(
    policy: &StoredSkillPolicy,
) -> Option<(SkillAuditFileMeta, Vec<ClientSource>)> {
    let dir = policy.effective_dir()?;
    let skill_md = dir.join("SKILL.md");
    let (fm_name, fm_desc, _, raw_skill_md, frontmatter_valid) =
        parse_skill_document(&skill_md).ok()?;
    let name = fm_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        if policy.name.trim().is_empty() {
            policy.slug.clone()
        } else {
            policy.name.clone()
        }
    });
    let description = if fm_desc.trim().is_empty() {
        policy.description.clone()
    } else {
        fm_desc
    };
    let subfiles = list_skill_companions(&dir);
    let mut clients = Vec::new();
    let mut locations = Vec::new();
    for dt in &policy.detached_targets {
        if let Some(c) = dt.client {
            if !clients.contains(&c) {
                clients.push(c);
            }
            locations.push(SkillLocationDto {
                client: c,
                path: dt.link_path.clone(),
                readonly: false,
                scope: SkillScopeKind::User,
            });
        }
    }
    let meta = SkillAuditFileMeta {
        dto: ManagedSkillItemDto {
            slug: policy.slug.clone(),
            name,
            description,
            installed_clients: clients.clone(),
            shared_agents_dir: false,
            readonly: false,
            subfiles,
            locations,
            installed_at: None,
            updated_at: Some(policy.updated_at.clone()),
            source_url: None,
            source_repo: None,
        },
        raw_bytes: raw_skill_md.len(),
        total_chars: raw_skill_md.chars().count(),
        frontmatter_valid,
    };
    Some((meta, clients))
}

pub fn collect_routable_skills(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    include_pinned: bool,
) -> WpResult<Vec<RoutableSkillCandidate>> {
    let policies = load_all_routing_policies(conn)?;
    let scanned = collect_workbench_items(data_root, roots);

    let mut by_slug: BTreeMap<String, RoutableSkillCandidate> = BTreeMap::new();

    for item in scanned {
        let slug = item.dto.slug.clone();
        let mode = policies
            .get(&slug)
            .map(|p| p.mode)
            .unwrap_or(SkillRoutingMode::Pinned);
        if mode == SkillRoutingMode::Disabled {
            continue;
        }
        if !include_pinned && mode != SkillRoutingMode::Routed {
            continue;
        }
        if let Some(loc) = select_preferred_location(&item.raw_locations, None) {
            if is_managed_command_skill(&slug, &loc.dir_path) {
                continue;
            }
            by_slug.insert(
                slug.clone(),
                RoutableSkillCandidate {
                    slug,
                    name: item.dto.name,
                    description: item.dto.description,
                    source_dir: loc.dir_path.clone(),
                    installed_clients: item.dto.installed_clients,
                    routing_mode: mode,
                },
            );
        }
    }

    for (slug, pol) in &policies {
        if pol.mode != SkillRoutingMode::Routed || by_slug.contains_key(slug) {
            continue;
        }
        let Some(dir) = pol.effective_dir() else {
            continue;
        };
        if is_managed_command_skill(slug, &dir) {
            continue;
        }
        let (name, description) = match parse_skill_document(&dir.join("SKILL.md")) {
            Ok((fm_name, fm_desc, _, _, _)) => (
                fm_name
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| pol.name.clone()),
                if fm_desc.trim().is_empty() {
                    pol.description.clone()
                } else {
                    fm_desc
                },
            ),
            Err(_) => (pol.name.clone(), pol.description.clone()),
        };
        let clients: Vec<ClientSource> = pol
            .detached_targets
            .iter()
            .filter_map(|t| t.client)
            .collect();
        by_slug.insert(
            slug.clone(),
            RoutableSkillCandidate {
                slug: slug.clone(),
                name,
                description,
                source_dir: dir,
                installed_clients: clients,
                routing_mode: pol.mode,
            },
        );
    }

    Ok(by_slug.into_values().collect())
}

pub fn load_skill_content_and_companions(dir_path: &Path) -> Option<(String, Vec<String>)> {
    let skill_md = dir_path.join("SKILL.md");
    let raw_bytes = std::fs::read(&skill_md).ok()?;
    let raw_text = String::from_utf8_lossy(&raw_bytes);
    let cleaned = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);
    let content = if cleaned.len() > MAX_SKILL_CONTENT_BYTES {
        let mut end = MAX_SKILL_CONTENT_BYTES;
        while end > 0 && !cleaned.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}\n\n[truncated at 24KB]", &cleaned[..end])
    } else {
        cleaned.to_string()
    };
    let companions = list_skill_companions(dir_path);
    Some((content, companions))
}

fn list_skill_companions(dir_path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for subdir in ALLOWED_COMPANION_DIRS {
        let base = dir_path.join(subdir);
        if !base.is_dir() {
            continue;
        }
        for entry in WalkDir::new(&base)
            .max_depth(3)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            if let Ok(rel) = entry.path().strip_prefix(dir_path) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
            if out.len() >= 24 {
                return out;
            }
        }
    }
    out.sort();
    out
}
