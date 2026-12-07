use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use similar::TextDiff;
use uuid::Uuid;
use walkdir::WalkDir;

use crate::config::ResolvedClientRoots;
use crate::db::execute_batch_with_retry;
use crate::dto::common::ClientSource;
use crate::dto::workbench::{
    BatchDeleteSkillFailure, BatchDeleteSkillsRequest, BatchDeleteSkillsResponse,
    DeleteWorkbenchSkillQuery, ExtraSkillFileInput, InstallSkillBundleRequest,
    InstallSkillBundleResponse, ManagedSkillDetailDto, ManagedSkillItemDto,
    RestoreSkillBackupRequest, RestoreSkillBackupResponse, SkillBackupClientEntry,
    SkillBackupDiffResponse, SkillBackupItemDto, SkillBackupManifestDto, SkillLocationDto,
    SkillScopeKind, SkillSubfileDto, SkillWorkbenchDetailQuery, SkillWorkbenchListQuery,
    SkillWorkbenchListResponse, SkillWorkbenchMutationResponse, SyncWorkbenchSkillRequest,
    UpsertWorkbenchSkillRequest,
};
use crate::error::{WpError, WpResult};
use crate::progress::parse_github_owner_repo;
use crate::projects::{normalize_path_key, path_starts_with_boundary};
use crate::skills::{
    copy_dir_backup_no_reparse, copy_dir_lossless, is_reparse_or_symlink, parse_skill_frontmatter,
    rename_dir_with_retry,
};
use crate::workspace::{
    atomic_write, is_windows_reserved_device_name, slugify, strip_verbatim_prefix, validate_slug,
};

pub const PRIMARY_CLIENTS: [ClientSource; 4] = [
    ClientSource::Antigravity,
    ClientSource::Codex,
    ClientSource::Claude,
    ClientSource::T3,
];

pub(crate) const ALLOWED_COMPANION_DIRS: [&str; 4] =
    ["scripts", "references", "examples", "resources"];
const MAX_SUBFILE_PREVIEW_BYTES: u64 = 64 * 1024;
const MAX_SCAN_DEPTH: usize = 3;

pub fn is_primary_client(client: ClientSource) -> bool {
    PRIMARY_CLIENTS.contains(&client)
}

pub fn validate_primary_client(client: ClientSource) -> WpResult<()> {
    if is_primary_client(client) {
        Ok(())
    } else {
        Err(WpError::Validation(format!(
            "unsupported client '{}' for 4-client studio (expected antigravity, codex, claude, or t3)",
            client.as_str()
        )))
    }
}

pub(crate) fn effective_t3_root(data_root: &Path, roots: &ResolvedClientRoots) -> PathBuf {
    if let Some(dir) = roots.t3_export_dir.clone() {
        return dir;
    }
    if roots.use_system_defaults {
        if let Some(home) = crate::config::system_home_dir() {
            let native_t3 = home.join(".t3");
            if native_t3.is_dir() {
                return native_t3;
            }
        }
    }
    data_root.join("exports").join("t3")
}

pub(crate) fn effective_client_user_skills_dir(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client: ClientSource,
) -> WpResult<PathBuf> {
    validate_primary_client(client)?;
    let isolated_base = data_root.join("isolated_clients");
    let dir = match client {
        ClientSource::Antigravity => roots
            .gemini_root
            .clone()
            .unwrap_or_else(|| isolated_base.join(".gemini"))
            .join("config")
            .join("skills"),
        ClientSource::Codex => roots
            .codex_home
            .clone()
            .unwrap_or_else(|| isolated_base.join(".codex"))
            .join("skills"),
        ClientSource::Claude => roots
            .claude_home
            .clone()
            .unwrap_or_else(|| isolated_base.join(".claude"))
            .join("skills"),
        ClientSource::T3 => effective_t3_root(data_root, roots).join("skills"),
        _ => unreachable!(),
    };
    Ok(dir)
}

type TimestampPair = (DateTime<Utc>, String);

struct SkillTimestamps {
    installed_at: Option<TimestampPair>,
    updated_at: Option<TimestampPair>,
}

#[derive(Debug, Clone)]
pub(crate) struct DiscoveredLocation {
    pub slug: String,
    pub display_name: String,
    pub description: String,
    pub client: ClientSource,
    pub dir_path: PathBuf,
    pub display_path: String,
    pub readonly: bool,
    pub scope: SkillScopeKind,
    pub installed_at: Option<TimestampPair>,
    pub updated_at: Option<TimestampPair>,
    pub source_url: Option<String>,
    pub source_repo: Option<String>,
    pub subfiles: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct SkillLockEntry {
    source_url: Option<String>,
    source_repo: Option<String>,
    installed_at: Option<TimestampPair>,
    updated_at: Option<TimestampPair>,
}

#[derive(Debug, Deserialize)]
struct RawSkillLockFile {
    #[serde(default)]
    skills: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, Default)]
struct RawSkillLockEntry {
    #[serde(default)]
    source: Option<String>,
    #[serde(default, rename = "sourceType", alias = "source_type")]
    source_type: Option<String>,
    #[serde(default, rename = "sourceUrl", alias = "source_url")]
    source_url: Option<String>,
    #[serde(default, rename = "installedAt", alias = "installed_at")]
    installed_at: Option<String>,
    #[serde(default, rename = "updatedAt", alias = "updated_at")]
    updated_at: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct WorkbenchSkillInternal {
    pub dto: ManagedSkillItemDto,
    pub raw_locations: Vec<DiscoveredLocation>,
}

#[derive(Debug, Clone)]
pub(crate) struct SkillAuditFileMeta {
    pub dto: ManagedSkillItemDto,
    pub raw_bytes: usize,
    pub total_chars: usize,
    pub frontmatter_valid: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SkillAuditScanResult {
    pub skills: Vec<SkillAuditFileMeta>,
    pub client_counts: BTreeMap<String, usize>,
}

impl SkillAuditScanResult {
    pub(crate) fn to_list_response(&self) -> SkillWorkbenchListResponse {
        SkillWorkbenchListResponse {
            skills: self.skills.iter().map(|s| s.dto.clone()).collect(),
            client_counts: self.client_counts.clone(),
        }
    }
}

/// Single-pass workbench scan for skill auditing: collects all workbench items ONCE
/// and reads only each skill's preferred `SKILL.md` directly (no N+1 directory scans
/// or companion subfile preview reads).
pub(crate) fn scan_workbench_skills_for_audit(
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> SkillAuditScanResult {
    let all_items = collect_workbench_items(data_root, roots);
    let mut client_counts: BTreeMap<String, usize> = BTreeMap::new();
    for cs in PRIMARY_CLIENTS {
        client_counts.insert(cs.as_str().to_string(), 0);
    }

    let mut skills = Vec::with_capacity(all_items.len());
    for item in all_items {
        for cs in &item.dto.installed_clients {
            if let Some(cnt) = client_counts.get_mut(cs.as_str()) {
                *cnt += 1;
            }
        }

        let (raw_bytes, total_chars, frontmatter_valid) =
            if let Some(chosen_loc) = select_preferred_location(&item.raw_locations, None) {
                let skill_md_path = chosen_loc.dir_path.join("SKILL.md");
                match parse_skill_document(&skill_md_path) {
                    Ok((_, _, _, raw_skill_md, fm_valid)) => {
                        (raw_skill_md.len(), raw_skill_md.chars().count(), fm_valid)
                    }
                    Err(_) => (
                        item.dto.description.len(),
                        item.dto.description.chars().count(),
                        true,
                    ),
                }
            } else {
                (
                    item.dto.description.len(),
                    item.dto.description.chars().count(),
                    true,
                )
            };

        skills.push(SkillAuditFileMeta {
            dto: item.dto,
            raw_bytes,
            total_chars,
            frontmatter_valid,
        });
    }

    SkillAuditScanResult {
        skills,
        client_counts,
    }
}

pub fn list_workbench_skills(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    query: SkillWorkbenchListQuery,
) -> WpResult<SkillWorkbenchListResponse> {
    list_workbench_skills_internal(None, data_root, roots, query)
}

pub fn list_workbench_skills_with_conn(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    query: SkillWorkbenchListQuery,
) -> WpResult<SkillWorkbenchListResponse> {
    list_workbench_skills_internal(Some(conn), data_root, roots, query)
}

fn list_workbench_skills_internal(
    conn: Option<&Connection>,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    query: SkillWorkbenchListQuery,
) -> WpResult<SkillWorkbenchListResponse> {
    if let Some(c) = query.client {
        validate_primary_client(c)?;
    }

    let all_items = collect_workbench_items_internal(conn, data_root, roots);
    let mut client_counts: BTreeMap<String, usize> = BTreeMap::new();
    for cs in PRIMARY_CLIENTS {
        client_counts.insert(cs.as_str().to_string(), 0);
    }

    for item in &all_items {
        for cs in &item.dto.installed_clients {
            if let Some(cnt) = client_counts.get_mut(cs.as_str()) {
                *cnt += 1;
            }
        }
    }

    let skills: Vec<ManagedSkillItemDto> = match query.client {
        Some(filter_client) => all_items
            .into_iter()
            .filter(|item| item.dto.installed_clients.contains(&filter_client))
            .map(|item| item.dto)
            .collect(),
        None => all_items.into_iter().map(|item| item.dto).collect(),
    };

    Ok(SkillWorkbenchListResponse {
        skills,
        client_counts,
    })
}

pub fn get_workbench_skill_detail(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    slug: &str,
    query: SkillWorkbenchDetailQuery,
) -> WpResult<ManagedSkillDetailDto> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    validate_slug(&clean_slug)?;
    if let Some(c) = query.client {
        validate_primary_client(c)?;
    }

    let all_items = collect_workbench_items(data_root, roots);
    let found = all_items
        .into_iter()
        .find(|item| item.dto.slug == clean_slug)
        .ok_or_else(|| WpError::NotFound(format!("skill '{clean_slug}' not found")))?;

    let chosen_loc = select_preferred_location(&found.raw_locations, query.client)
        .ok_or_else(|| WpError::NotFound(format!("skill '{clean_slug}' has no readable path")))?;

    let skill_md_path = chosen_loc.dir_path.join("SKILL.md");
    let (fm_name, fm_desc, body_markdown, raw_skill_md, frontmatter_valid) =
        parse_skill_document(&skill_md_path)?;

    let subfiles = inspect_subfiles_with_preview(&chosen_loc.dir_path);
    let selected_client = if is_primary_client(chosen_loc.client) {
        Some(chosen_loc.client)
    } else {
        query.client
    };

    Ok(ManagedSkillDetailDto {
        slug: found.dto.slug,
        name: fm_name.unwrap_or(found.dto.name),
        description: if fm_desc.is_empty() {
            found.dto.description
        } else {
            fm_desc
        },
        body_markdown,
        raw_skill_md,
        frontmatter_valid,
        subfiles,
        installed_clients: found.dto.installed_clients,
        locations: found.dto.locations,
        shared_agents_dir: found.dto.shared_agents_dir,
        readonly: chosen_loc.readonly,
        selected_client,
        installed_at: found.dto.installed_at,
        updated_at: found.dto.updated_at,
        source_url: found.dto.source_url,
        source_repo: found.dto.source_repo,
    })
}

pub fn upsert_workbench_skill(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: UpsertWorkbenchSkillRequest,
) -> WpResult<SkillWorkbenchMutationResponse> {
    let slug = req.slug.trim().to_ascii_lowercase();
    validate_slug(&slug)?;

    let description = req.description.trim().to_string();
    if description.is_empty() {
        return Err(WpError::Validation(
            "skill description cannot be empty".to_string(),
        ));
    }

    let target_clients = normalize_primary_targets(&req.target_clients)?;
    let validated_extras = validate_extra_files(&req.extra_files)?;

    let display_name = {
        let trimmed = req.name.trim();
        if trimmed.is_empty() {
            slug.clone()
        } else {
            trimmed.to_string()
        }
    };
    let rendered_skill_md =
        render_official_skill_md(&slug, &display_name, &description, &req.body_markdown);

    let mut target_dirs: Vec<(ClientSource, PathBuf)> = Vec::with_capacity(target_clients.len());
    for &client in &target_clients {
        let dst = resolve_upsert_target_dir(data_root, roots, client, &slug)?;
        target_dirs.push((client, dst));
    }

    // Back up any existing target directories BEFORE modifying disk
    let backup_path = backup_skill_dirs(data_root, &slug, "upsert", &target_dirs)?;

    // Track canonical target keys being updated in this request so junctions to untouched shared dirs
    // are materialized into independent directories before writing.
    let updating_canon_keys: HashSet<String> = target_dirs
        .iter()
        .filter_map(|(_, p)| std::fs::canonicalize(p).ok())
        .map(|c| normalize_path_key(&strip_verbatim_prefix(&c)))
        .collect();

    let mut written_paths: Vec<String> = Vec::with_capacity(target_dirs.len());
    for (_, dst_dir) in &target_dirs {
        if let Ok(smeta) = std::fs::symlink_metadata(dst_dir) {
            if is_reparse_or_symlink(&smeta) {
                // If dst_dir is a junction pointing outside our explicit target set (e.g. .claude/skills/x -> .agents/skills/x
                // when Codex wasn't selected), materialize a real directory copy first.
                let target_canon = std::fs::canonicalize(dst_dir)
                    .ok()
                    .map(|c| normalize_path_key(&strip_verbatim_prefix(&c)));
                let points_to_other = target_canon.is_none_or(|ck| {
                    let own_lexical = normalize_path_key(&strip_verbatim_prefix(dst_dir));
                    ck != own_lexical && !updating_canon_keys.contains(&ck)
                });
                if points_to_other {
                    materialize_junction_in_place(data_root, dst_dir)?;
                }
            }
        }

        std::fs::create_dir_all(dst_dir)?;
        atomic_write(&dst_dir.join("SKILL.md"), &rendered_skill_md)?;
        for (rel, content) in &validated_extras {
            atomic_write(&dst_dir.join(rel), content)?;
        }
        written_paths.push(strip_verbatim_prefix(dst_dir));
    }

    // Keep SSOT skill copy & metadata table updated too
    let ssot_dir = data_root.join("ssot").join("skills").join(&slug);
    if let Some((_, first_dst)) = target_dirs.first() {
        sync_copy_to_ssot(
            conn,
            data_root,
            &slug,
            &description,
            target_clients[0],
            first_dst,
            &ssot_dir,
        )?;
    }

    let refreshed = collect_workbench_items(data_root, roots)
        .into_iter()
        .find(|i| i.dto.slug == slug)
        .map(|i| i.dto);

    Ok(SkillWorkbenchMutationResponse {
        slug,
        skill: refreshed,
        affected_clients: target_clients,
        written_paths,
        removed_paths: Vec::new(),
        backup_path,
    })
}

pub fn sync_workbench_skill(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    slug: &str,
    req: SyncWorkbenchSkillRequest,
) -> WpResult<SkillWorkbenchMutationResponse> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    validate_slug(&clean_slug)?;
    if let Some(sc) = req.source_client {
        validate_primary_client(sc)?;
    }
    let target_clients = normalize_primary_targets(&req.target_clients)?;

    let all_items = collect_workbench_items(data_root, roots);
    let found = all_items
        .into_iter()
        .find(|i| i.dto.slug == clean_slug)
        .ok_or_else(|| WpError::NotFound(format!("skill '{clean_slug}' not found")))?;

    let src_loc =
        select_sync_source_location(&found.raw_locations, req.source_client).ok_or_else(|| {
            WpError::NotFound(format!(
                "source skill directory for '{clean_slug}' not found"
            ))
        })?;
    let canon_src = std::fs::canonicalize(&src_loc.dir_path).map_err(|e| {
        WpError::NotFound(format!(
            "source skill directory '{}' unavailable: {e}",
            src_loc.dir_path.display()
        ))
    })?;
    let src_canon_key = normalize_path_key(&strip_verbatim_prefix(&canon_src));

    let mut targets_to_write: Vec<(ClientSource, PathBuf)> = Vec::new();
    for &client in &target_clients {
        let dst = effective_client_user_skills_dir(data_root, roots, client)?.join(&clean_slug);
        if let Ok(canon_dst) = std::fs::canonicalize(&dst) {
            let dst_key = normalize_path_key(&strip_verbatim_prefix(&canon_dst));
            let dst_is_junction = std::fs::symlink_metadata(&dst)
                .map(|m| is_reparse_or_symlink(&m))
                .unwrap_or(false);
            if dst_key == src_canon_key && !dst_is_junction {
                continue;
            }
        }
        targets_to_write.push((client, dst));
    }

    let backup_path = backup_skill_dirs(data_root, &clean_slug, "sync", &targets_to_write)?;

    let tmp_root = data_root.join("tmp");
    std::fs::create_dir_all(&tmp_root)?;

    let mut written_paths = Vec::with_capacity(targets_to_write.len());
    for (_, dst_dir) in &targets_to_write {
        stage_and_replace_dir(&canon_src, dst_dir, &tmp_root)?;
        written_paths.push(strip_verbatim_prefix(dst_dir));
    }

    let ssot_dir = data_root.join("ssot").join("skills").join(&clean_slug);
    let origin_client = if is_primary_client(src_loc.client) {
        src_loc.client
    } else {
        target_clients[0]
    };
    let _ = sync_copy_to_ssot(
        conn,
        data_root,
        &clean_slug,
        &found.dto.description,
        origin_client,
        &canon_src,
        &ssot_dir,
    );

    let refreshed = collect_workbench_items(data_root, roots)
        .into_iter()
        .find(|i| i.dto.slug == clean_slug)
        .map(|i| i.dto);

    Ok(SkillWorkbenchMutationResponse {
        slug: clean_slug,
        skill: refreshed,
        affected_clients: target_clients,
        written_paths,
        removed_paths: Vec::new(),
        backup_path,
    })
}

pub fn delete_workbench_skill(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    slug: &str,
    query: DeleteWorkbenchSkillQuery,
) -> WpResult<SkillWorkbenchMutationResponse> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    validate_slug(&clean_slug)?;

    let all_items = collect_workbench_items(data_root, roots);
    let found = all_items
        .into_iter()
        .find(|i| i.dto.slug == clean_slug)
        .ok_or_else(|| WpError::NotFound(format!("skill '{clean_slug}' not found")))?;

    let delete_all = query.all == Some(true);
    let mut explicit_clients = false;
    let target_clients: Vec<ClientSource> = if let Some(ref raw_clients) = query.clients {
        let parsed = parse_clients_csv(raw_clients)?;
        if parsed.is_empty() && !delete_all {
            return Err(WpError::PathSafety(
                "specify ?clients=claude,codex or ?all=true when deleting a skill".to_string(),
            ));
        }
        if !parsed.is_empty() {
            explicit_clients = true;
            parsed
        } else {
            found.dto.installed_clients.clone()
        }
    } else if delete_all {
        found.dto.installed_clients.clone()
    } else {
        return Err(WpError::PathSafety(
            "specify ?clients=claude,codex or ?all=true when deleting a skill".to_string(),
        ));
    };

    // Pre-validate: refuse deleting readonly builtin/plugin locations with 400 PathSafety
    let mut dirs_to_delete: Vec<(ClientSource, PathBuf)> = Vec::new();
    let mut affected_clients: Vec<ClientSource> = Vec::new();
    for &client in &target_clients {
        let client_locs: Vec<&DiscoveredLocation> = found
            .raw_locations
            .iter()
            .filter(|l| l.client == client)
            .collect();
        if client_locs.is_empty() {
            if delete_all && !explicit_clients {
                continue;
            }
            return Err(WpError::NotFound(format!(
                "skill '{clean_slug}' is not installed in client '{}'",
                client.as_str()
            )));
        }
        let writable: Vec<&DiscoveredLocation> = client_locs
            .iter()
            .copied()
            .filter(|l| !l.readonly)
            .collect();
        if writable.is_empty() {
            if delete_all && !explicit_clients {
                continue;
            }
            return Err(WpError::PathSafety(format!(
                "cannot delete read-only builtin/plugin skill '{clean_slug}' from client '{}'",
                client.as_str()
            )));
        }
        for loc in writable {
            validate_deletable_skill_dir(data_root, roots, client, &loc.dir_path)?;
            dirs_to_delete.push((client, loc.dir_path.clone()));
            if !affected_clients.contains(&client) {
                affected_clients.push(client);
            }
        }
    }

    if delete_all {
        let ssot_dir = data_root.join("ssot").join("skills").join(&clean_slug);
        if std::fs::symlink_metadata(&ssot_dir).is_ok() {
            dirs_to_delete.push((ClientSource::Manual, ssot_dir));
        }
    }

    if dirs_to_delete.is_empty() {
        return Err(WpError::PathSafety(format!(
            "cannot delete read-only skill '{clean_slug}'"
        )));
    }

    // 1. Create timestamped backup under <data_dir>/backups/skills/ BEFORE deleting anything
    let backup_path = backup_skill_dirs(data_root, &clean_slug, "delete", &dirs_to_delete)?;

    // 2. Protect non-deleted clients whose skill dir is a junction pointing to a directory we are about to delete
    let deleting_target_set: HashSet<ClientSource> = affected_clients.iter().copied().collect();
    let deleting_real_canons: HashSet<String> = dirs_to_delete
        .iter()
        .filter(|(_, p)| {
            std::fs::symlink_metadata(p)
                .map(|m| !is_reparse_or_symlink(&m))
                .unwrap_or(false)
        })
        .filter_map(|(_, p)| std::fs::canonicalize(p).ok())
        .map(|c| normalize_path_key(&strip_verbatim_prefix(&c)))
        .collect();

    if !deleting_real_canons.is_empty() {
        for loc in &found.raw_locations {
            if deleting_target_set.contains(&loc.client) || loc.readonly {
                continue;
            }
            if let Ok(smeta) = std::fs::symlink_metadata(&loc.dir_path) {
                if is_reparse_or_symlink(&smeta) {
                    if let Ok(canon) = std::fs::canonicalize(&loc.dir_path) {
                        let ck = normalize_path_key(&strip_verbatim_prefix(&canon));
                        if deleting_real_canons.contains(&ck) {
                            materialize_junction_in_place(data_root, &loc.dir_path)?;
                        }
                    }
                }
            }
        }
    }

    // 3. Remove each directory safely (unlinking junctions without recursing into target!)
    let mut removed_paths = Vec::with_capacity(dirs_to_delete.len());
    for (_, dir_path) in &dirs_to_delete {
        remove_skill_dir_safely(dir_path)?;
        removed_paths.push(strip_verbatim_prefix(dir_path));
    }

    if delete_all {
        let _ = conn.execute("DELETE FROM ssot_skills WHERE name = ?1", [&clean_slug]);
    }

    let refreshed = collect_workbench_items(data_root, roots)
        .into_iter()
        .find(|i| i.dto.slug == clean_slug)
        .map(|i| i.dto);

    Ok(SkillWorkbenchMutationResponse {
        slug: clean_slug,
        skill: refreshed,
        affected_clients,
        written_paths: Vec::new(),
        removed_paths,
        backup_path,
    })
}

pub fn batch_delete_workbench_skills(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: BatchDeleteSkillsRequest,
) -> WpResult<BatchDeleteSkillsResponse> {
    let mut deleted: Vec<String> = Vec::new();
    let mut deleted_seen: HashSet<String> = HashSet::new();
    let mut deleted_all_slugs: HashSet<String> = HashSet::new();
    let mut deleted_clients_by_slug: HashMap<String, HashSet<ClientSource>> = HashMap::new();
    let mut skipped_readonly: Vec<String> = Vec::new();
    let mut skipped_seen: HashSet<String> = HashSet::new();
    let mut failed: Vec<BatchDeleteSkillFailure> = Vec::new();
    let mut backup_paths: Vec<String> = Vec::new();

    for item in req.items {
        let clean_slug = item.slug.trim().to_ascii_lowercase();
        if let Err(err) = validate_slug(&clean_slug) {
            failed.push(BatchDeleteSkillFailure {
                slug: item.slug,
                error: err.to_string(),
            });
            continue;
        }

        let delete_all = item.all == Some(true);
        let raw_clients = item.clients.as_deref().unwrap_or(&[]);
        if delete_all && !raw_clients.is_empty() {
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug,
                error: "cannot specify both 'clients' and 'all: true'".to_string(),
            });
            continue;
        }
        if !delete_all && raw_clients.is_empty() {
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug,
                error: "specify 'clients' or 'all: true' when batch-deleting a skill".to_string(),
            });
            continue;
        }

        let mut target_clients: Vec<ClientSource> = Vec::new();
        let mut client_err: Option<String> = None;
        for &client in raw_clients {
            if let Err(err) = validate_primary_client(client) {
                client_err = Some(err.to_string());
                break;
            }
            if !target_clients.contains(&client) {
                target_clients.push(client);
            }
        }
        if let Some(error) = client_err {
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug,
                error,
            });
            continue;
        }

        if deleted_all_slugs.contains(&clean_slug) {
            continue;
        }
        if !delete_all {
            if let Some(prev_deleted) = deleted_clients_by_slug.get(&clean_slug) {
                target_clients.retain(|c| !prev_deleted.contains(c));
                if target_clients.is_empty() {
                    continue;
                }
            }
        }

        let all_items = collect_workbench_items(data_root, roots);
        let Some(found) = all_items.into_iter().find(|i| i.dto.slug == clean_slug) else {
            if delete_all && deleted_clients_by_slug.contains_key(&clean_slug) {
                deleted_all_slugs.insert(clean_slug);
                continue;
            }
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug.clone(),
                error: format!("skill '{clean_slug}' not found"),
            });
            continue;
        };

        let mut dirs_to_delete: Vec<(ClientSource, PathBuf)> = Vec::new();
        let mut deleting_clients: HashSet<ClientSource> = HashSet::new();
        let mut saw_readonly = false;
        let mut item_err: Option<String> = None;

        if delete_all {
            if found.dto.readonly {
                if !deleted_seen.contains(&clean_slug) && skipped_seen.insert(clean_slug.clone()) {
                    skipped_readonly.push(clean_slug);
                }
                continue;
            }

            for loc in &found.raw_locations {
                if !is_primary_client(loc.client) {
                    continue;
                }
                if loc.readonly {
                    saw_readonly = true;
                    continue;
                }
                if let Err(err) =
                    validate_deletable_skill_dir(data_root, roots, loc.client, &loc.dir_path)
                {
                    item_err = Some(err.to_string());
                    break;
                }
                dirs_to_delete.push((loc.client, loc.dir_path.clone()));
                deleting_clients.insert(loc.client);
            }

            if item_err.is_none() {
                let ssot_dir = data_root.join("ssot").join("skills").join(&clean_slug);
                if std::fs::symlink_metadata(&ssot_dir).is_ok() {
                    dirs_to_delete.push((ClientSource::Manual, ssot_dir));
                }
            }
        } else {
            for &client in &target_clients {
                if !found.raw_locations.iter().any(|l| l.client == client) {
                    item_err = Some(format!(
                        "skill '{clean_slug}' is not installed in client '{}'",
                        client.as_str()
                    ));
                    break;
                }
            }

            if item_err.is_none() {
                for &client in &target_clients {
                    let writable: Vec<&DiscoveredLocation> = found
                        .raw_locations
                        .iter()
                        .filter(|l| l.client == client && !l.readonly)
                        .collect();
                    if writable.is_empty() {
                        saw_readonly = true;
                        continue;
                    }
                    for loc in writable {
                        if let Err(err) =
                            validate_deletable_skill_dir(data_root, roots, client, &loc.dir_path)
                        {
                            item_err = Some(err.to_string());
                            break;
                        }
                        dirs_to_delete.push((client, loc.dir_path.clone()));
                        deleting_clients.insert(client);
                    }
                    if item_err.is_some() {
                        break;
                    }
                }
            }
        }

        if let Some(error) = item_err {
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug,
                error,
            });
            continue;
        }

        if dirs_to_delete.is_empty() {
            if saw_readonly {
                if !deleted_seen.contains(&clean_slug) && skipped_seen.insert(clean_slug.clone()) {
                    skipped_readonly.push(clean_slug);
                }
            } else {
                failed.push(BatchDeleteSkillFailure {
                    slug: clean_slug.clone(),
                    error: format!("no deletable skill directories found for '{clean_slug}'"),
                });
            }
            continue;
        }

        // 1. Create timestamped backup under <data_dir>/backups/skills/ BEFORE deleting anything
        match backup_skill_dirs(data_root, &clean_slug, "delete", &dirs_to_delete) {
            Ok(Some(path)) => backup_paths.push(path),
            Ok(None) => {}
            Err(err) => {
                failed.push(BatchDeleteSkillFailure {
                    slug: clean_slug,
                    error: err.to_string(),
                });
                continue;
            }
        }

        // 2. Protect non-deleted clients whose skill dir is a junction pointing to a directory we are about to delete
        let deleting_real_canons: HashSet<String> = dirs_to_delete
            .iter()
            .filter(|(_, p)| {
                std::fs::symlink_metadata(p)
                    .map(|m| !is_reparse_or_symlink(&m))
                    .unwrap_or(false)
            })
            .filter_map(|(_, p)| std::fs::canonicalize(p).ok())
            .map(|c| normalize_path_key(&strip_verbatim_prefix(&c)))
            .collect();

        let mut mat_err: Option<String> = None;
        if !deleting_real_canons.is_empty() {
            for loc in &found.raw_locations {
                if deleting_clients.contains(&loc.client) || loc.readonly {
                    continue;
                }
                if let Ok(smeta) = std::fs::symlink_metadata(&loc.dir_path) {
                    if is_reparse_or_symlink(&smeta) {
                        if let Ok(canon) = std::fs::canonicalize(&loc.dir_path) {
                            let ck = normalize_path_key(&strip_verbatim_prefix(&canon));
                            if deleting_real_canons.contains(&ck) {
                                if let Err(err) =
                                    materialize_junction_in_place(data_root, &loc.dir_path)
                                {
                                    mat_err = Some(err.to_string());
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(error) = mat_err {
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug,
                error,
            });
            continue;
        }

        // 3. Remove each directory safely (unlinking junctions without recursing into target!)
        let mut rm_err: Option<String> = None;
        for (_, dir_path) in &dirs_to_delete {
            if let Err(err) = remove_skill_dir_safely(dir_path) {
                rm_err = Some(err.to_string());
                break;
            }
        }
        if let Some(error) = rm_err {
            failed.push(BatchDeleteSkillFailure {
                slug: clean_slug,
                error,
            });
            continue;
        }

        if delete_all {
            let _ = conn.execute("DELETE FROM ssot_skills WHERE name = ?1", [&clean_slug]);
            deleted_all_slugs.insert(clean_slug.clone());
        }
        if !deleting_clients.is_empty() {
            deleted_clients_by_slug
                .entry(clean_slug.clone())
                .or_default()
                .extend(deleting_clients);
        }

        if deleted_seen.insert(clean_slug.clone()) {
            if delete_all && saw_readonly {
                if skipped_seen.insert(clean_slug.clone()) {
                    skipped_readonly.push(clean_slug.clone());
                }
            } else if skipped_seen.remove(&clean_slug) {
                skipped_readonly.retain(|s| s != &clean_slug);
            }
            deleted.push(clean_slug);
        } else if delete_all && saw_readonly && skipped_seen.insert(clean_slug.clone()) {
            skipped_readonly.push(clean_slug);
        }
    }

    Ok(BatchDeleteSkillsResponse {
        deleted,
        skipped_readonly,
        failed,
        backup_paths,
    })
}

// --- Internal Scanning & Helpers ---

pub(crate) fn collect_workbench_items(
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> Vec<WorkbenchSkillInternal> {
    collect_workbench_items_internal(None, data_root, roots)
}

pub(crate) fn collect_workbench_items_internal(
    conn: Option<&Connection>,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> Vec<WorkbenchSkillInternal> {
    let mut raw_locations: Vec<DiscoveredLocation> = Vec::new();
    let isolated_base = data_root.join("isolated_clients");

    // 1. Antigravity: user skills + read-only plugin skills
    let gemini_root = roots.gemini_root.clone().or_else(|| {
        if !roots.use_system_defaults {
            Some(isolated_base.join(".gemini"))
        } else {
            None
        }
    });
    if let Some(ref g) = gemini_root {
        let mut ag_visited = HashSet::new();
        scan_client_skill_tree(
            &g.join("config").join("skills"),
            ClientSource::Antigravity,
            false,
            SkillScopeKind::User,
            0,
            &mut ag_visited,
            &mut raw_locations,
        );
        if let Some(ref ag_alt) = roots.antigravity_root {
            scan_client_skill_tree(
                &ag_alt.join("skills"),
                ClientSource::Antigravity,
                false,
                SkillScopeKind::User,
                0,
                &mut ag_visited,
                &mut raw_locations,
            );
        }
        scan_antigravity_plugins(
            &g.join("config").join("plugins"),
            &mut ag_visited,
            &mut raw_locations,
        );
    }

    // 2. Codex (ChatGPT): user skills + builtin .system + shared ~/.agents/skills
    let codex_home = roots.codex_home.clone().or_else(|| {
        if !roots.use_system_defaults {
            Some(isolated_base.join(".codex"))
        } else {
            None
        }
    });
    let mut codex_visited = HashSet::new();
    if let Some(ref c) = codex_home {
        let codex_skills = c.join("skills");
        scan_client_skill_tree(
            &codex_skills,
            ClientSource::Codex,
            false,
            SkillScopeKind::User,
            0,
            &mut codex_visited,
            &mut raw_locations,
        );
        scan_client_skill_tree(
            &codex_skills.join(".system"),
            ClientSource::Codex,
            true,
            SkillScopeKind::Builtin,
            0,
            &mut codex_visited,
            &mut raw_locations,
        );
    }
    if let Some(ref agents_dir) = roots.agents_skills_dir {
        scan_client_skill_tree(
            agents_dir,
            ClientSource::Codex,
            false,
            SkillScopeKind::SharedAgents,
            0,
            &mut codex_visited,
            &mut raw_locations,
        );
    }

    // 3. Claude: user skills (~/.claude/skills, independent visited set so junctions to .agents/skills count!)
    let claude_home = roots.claude_home.clone().or_else(|| {
        if !roots.use_system_defaults {
            Some(isolated_base.join(".claude"))
        } else {
            None
        }
    });
    if let Some(ref cl) = claude_home {
        let mut claude_visited = HashSet::new();
        scan_client_skill_tree(
            &cl.join("skills"),
            ClientSource::Claude,
            false,
            SkillScopeKind::User,
            0,
            &mut claude_visited,
            &mut raw_locations,
        );
    }

    // 4. T3: <t3_root>/skills
    let t3_skills = effective_t3_root(data_root, roots).join("skills");
    if t3_skills.is_dir() {
        let mut t3_visited = HashSet::new();
        scan_client_skill_tree(
            &t3_skills,
            ClientSource::T3,
            false,
            SkillScopeKind::User,
            0,
            &mut t3_visited,
            &mut raw_locations,
        );
    }

    // 4b. Custom/overridden client global skills_dir & tracked project .agents/skills
    if let Some(c) = conn {
        let adapters =
            crate::client_registry::resolve_all_client_adapters(Some(c), data_root, roots);
        let mut custom_visited = HashSet::new();
        for adapter in adapters {
            if !adapter.is_custom && adapter.is_primary {
                continue;
            }
            if let Some(ref sdir) = adapter.skills_dir {
                if sdir.is_dir() {
                    let mapped =
                        ClientSource::from_db_str(&adapter.id).unwrap_or(ClientSource::Manual);
                    scan_client_skill_tree(
                        sdir,
                        mapped,
                        false,
                        SkillScopeKind::User,
                        0,
                        &mut custom_visited,
                        &mut raw_locations,
                    );
                }
            }
        }
        if let Ok(mut stmt) = c.prepare(
            "SELECT local_path FROM projects
             WHERE status != 'archived' AND local_path IS NOT NULL AND TRIM(local_path) != ''",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                let mut proj_visited = HashSet::new();
                for lp in rows.flatten() {
                    let root = PathBuf::from(lp.trim());
                    if !root.is_dir() {
                        continue;
                    }
                    let shared_proj = root.join(".agents").join("skills");
                    if shared_proj.is_dir() {
                        scan_client_skill_tree(
                            &shared_proj,
                            ClientSource::Manual,
                            false,
                            SkillScopeKind::SharedAgents,
                            0,
                            &mut proj_visited,
                            &mut raw_locations,
                        );
                    }
                    for (cid, subrel) in [
                        (ClientSource::Codex, ".codex/skills"),
                        (ClientSource::Antigravity, ".gemini/skills"),
                        (ClientSource::Claude, ".claude/skills"),
                        (ClientSource::T3, ".t3/skills"),
                    ] {
                        let pdir = root.join(subrel);
                        if pdir.is_dir() {
                            scan_client_skill_tree(
                                &pdir,
                                cid,
                                false,
                                SkillScopeKind::SharedAgents,
                                0,
                                &mut proj_visited,
                                &mut raw_locations,
                            );
                        }
                    }
                }
            }
        }
    }

    // 5. SSOT fallback for skills promoted to SSOT but not yet pushed to any client
    let ssot_skills = data_root.join("ssot").join("skills");
    if ssot_skills.is_dir() {
        let mut ssot_visited = HashSet::new();
        scan_client_skill_tree(
            &ssot_skills,
            ClientSource::Manual,
            false,
            SkillScopeKind::Ssot,
            0,
            &mut ssot_visited,
            &mut raw_locations,
        );
    }

    let lockfile_paths = collect_lockfile_candidates(
        data_root,
        roots,
        gemini_root.as_deref(),
        codex_home.as_deref(),
        claude_home.as_deref(),
        &t3_skills,
    );
    let lock_entries = load_skill_lockfiles(&lockfile_paths);

    // Group & deduplicate by slug
    let mut grouped: BTreeMap<String, Vec<DiscoveredLocation>> = BTreeMap::new();
    for loc in raw_locations {
        grouped.entry(loc.slug.clone()).or_default().push(loc);
    }

    let mut out = Vec::with_capacity(grouped.len());
    for (slug, mut locs) in grouped {
        let has_primary = locs.iter().any(|l| is_primary_client(l.client));
        if has_primary {
            // Keep SSOT out of visible locations when already installed in at least one real client,
            // while keeping it in raw_locations if needed.
        }

        // Order locations: User -> SharedAgents -> Builtin -> Plugin -> Ssot, then canonical client order
        locs.sort_by_key(|l| (scope_sort_rank(l.scope), client_sort_rank(l.client)));

        let installed_clients: Vec<ClientSource> = PRIMARY_CLIENTS
            .iter()
            .copied()
            .filter(|&cs| locs.iter().any(|l| l.client == cs))
            .collect();

        let shared_agents_dir = locs.iter().any(|l| l.scope == SkillScopeKind::SharedAgents);

        let visible_locs: Vec<&DiscoveredLocation> = if has_primary {
            locs.iter()
                .filter(|l| is_primary_client(l.client) || l.scope != SkillScopeKind::Ssot)
                .collect()
        } else {
            locs.iter().collect()
        };

        let readonly = !visible_locs.is_empty() && visible_locs.iter().all(|l| l.readonly);
        let primary_loc = visible_locs
            .iter()
            .copied()
            .find(|l| !l.readonly)
            .or_else(|| visible_locs.first().copied())
            .unwrap_or(&locs[0]);

        let lock_entry = lock_entries.get(&slug);

        let installed_at = lock_entry
            .and_then(|e| e.installed_at.as_ref().map(|(_, s)| s.clone()))
            .or_else(|| {
                visible_locs
                    .iter()
                    .filter_map(|l| l.installed_at.as_ref())
                    .min_by_key(|(dt, _)| *dt)
                    .map(|(_, s)| s.clone())
            });

        let fs_max_updated = visible_locs
            .iter()
            .filter_map(|l| l.updated_at.as_ref())
            .max_by_key(|(dt, _)| *dt);
        let lock_updated = lock_entry.and_then(|e| e.updated_at.as_ref());
        let latest_updated_at = match (fs_max_updated, lock_updated) {
            (Some(fs_pair), Some(lock_pair)) => {
                if lock_pair.0 >= fs_pair.0 {
                    Some(lock_pair.1.clone())
                } else {
                    Some(fs_pair.1.clone())
                }
            }
            (Some(fs_pair), None) => Some(fs_pair.1.clone()),
            (None, Some(lock_pair)) => Some(lock_pair.1.clone()),
            (None, None) => None,
        };

        let (source_url, source_repo) = lock_entry
            .and_then(|e| {
                e.source_url
                    .as_ref()
                    .map(|url| (Some(url.clone()), e.source_repo.clone()))
            })
            .or_else(|| {
                primary_loc
                    .source_url
                    .as_ref()
                    .map(|url| (Some(url.clone()), primary_loc.source_repo.clone()))
            })
            .or_else(|| {
                visible_locs.iter().find_map(|l| {
                    l.source_url
                        .as_ref()
                        .map(|url| (Some(url.clone()), l.source_repo.clone()))
                })
            })
            .unwrap_or((None, None));

        let mut merged_subfiles: BTreeMap<String, ()> = BTreeMap::new();
        for sf in &primary_loc.subfiles {
            merged_subfiles.insert(sf.clone(), ());
        }
        for l in &visible_locs {
            for sf in &l.subfiles {
                merged_subfiles.insert(sf.clone(), ());
            }
        }

        let location_dtos: Vec<SkillLocationDto> = visible_locs
            .iter()
            .map(|l| SkillLocationDto {
                client: l.client,
                path: l.display_path.clone(),
                readonly: l.readonly,
                scope: l.scope,
            })
            .collect();

        let dto = ManagedSkillItemDto {
            slug,
            name: primary_loc.display_name.clone(),
            description: primary_loc.description.clone(),
            installed_clients,
            shared_agents_dir,
            readonly,
            subfiles: merged_subfiles.into_keys().collect(),
            locations: location_dtos,
            installed_at,
            updated_at: latest_updated_at,
            source_url,
            source_repo,
        };

        out.push(WorkbenchSkillInternal {
            dto,
            raw_locations: locs,
        });
    }

    // Sort user-editable skills ahead of read-only builtin/plugin skills, then by multi-client count desc, then slug asc
    out.sort_by(|a, b| {
        a.dto
            .readonly
            .cmp(&b.dto.readonly)
            .then_with(|| {
                b.dto
                    .installed_clients
                    .len()
                    .cmp(&a.dto.installed_clients.len())
            })
            .then_with(|| a.dto.slug.cmp(&b.dto.slug))
    });

    out
}

fn scope_sort_rank(scope: SkillScopeKind) -> u8 {
    match scope {
        SkillScopeKind::User => 0,
        SkillScopeKind::SharedAgents => 1,
        SkillScopeKind::Builtin => 2,
        SkillScopeKind::Plugin => 3,
        SkillScopeKind::Ssot => 4,
    }
}

fn client_sort_rank(client: ClientSource) -> u8 {
    match client {
        ClientSource::Antigravity => 0,
        ClientSource::Codex => 1,
        ClientSource::Claude => 2,
        ClientSource::T3 => 3,
        ClientSource::Cindy => 4,
        ClientSource::Manual => 5,
    }
}

fn scan_antigravity_plugins(
    plugins_dir: &Path,
    visited: &mut HashSet<String>,
    out: &mut Vec<DiscoveredLocation>,
) {
    let Ok(rd) = std::fs::read_dir(plugins_dir) else {
        return;
    };
    let mut plugin_dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    plugin_dirs.sort();

    for plugin_dir in plugin_dirs {
        if !plugin_dir.is_dir() {
            continue;
        }
        let Some(plugin_name) = plugin_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if plugin_name.starts_with('.') {
            continue;
        }
        let skills_dir = plugin_dir.join("skills");
        if !skills_dir.is_dir() {
            continue;
        }

        // Some plugins place SKILL.md directly at plugins/<plugin>/skills/SKILL.md
        let direct_md = skills_dir.join("SKILL.md");
        if direct_md.is_file() {
            if let Ok(canon) = std::fs::canonicalize(&skills_dir) {
                let key = normalize_path_key(&strip_verbatim_prefix(&canon));
                if visited.insert(key) {
                    if let Some(loc) = build_discovered_location(
                        &skills_dir,
                        plugin_name,
                        ClientSource::Antigravity,
                        true,
                        SkillScopeKind::Plugin,
                    ) {
                        out.push(loc);
                    }
                }
            }
        }

        // Also scan nested plugins/<plugin>/skills/<sub_skill>/SKILL.md
        scan_client_skill_tree(
            &skills_dir,
            ClientSource::Antigravity,
            true,
            SkillScopeKind::Plugin,
            0,
            visited,
            out,
        );
    }
}

fn scan_client_skill_tree(
    dir: &Path,
    client: ClientSource,
    readonly: bool,
    scope: SkillScopeKind,
    depth: usize,
    visited: &mut HashSet<String>,
    out: &mut Vec<DiscoveredLocation>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();

    for entry_path in entries {
        let Some(dir_name) = entry_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if dir_name.starts_with('.')
            || dir_name == "node_modules"
            || dir_name == "__pycache__"
            || dir_name == "target"
        {
            continue;
        }
        // Skip companion folders when scanning inside a plugin's root skills/ folder that also had SKILL.md
        if depth == 0
            && scope == SkillScopeKind::Plugin
            && ALLOWED_COMPANION_DIRS.contains(&dir_name)
            && !entry_path.join("SKILL.md").is_file()
        {
            continue;
        }

        let Ok(meta) = std::fs::metadata(&entry_path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&entry_path) else {
            continue;
        };
        let canon_key = normalize_path_key(&strip_verbatim_prefix(&canon));
        if !visited.insert(canon_key) {
            continue;
        }

        let skill_md = entry_path.join("SKILL.md");
        if std::fs::metadata(&skill_md).is_ok_and(|m| m.is_file()) {
            if let Some(loc) =
                build_discovered_location(&entry_path, dir_name, client, readonly, scope)
            {
                out.push(loc);
            }
        } else if depth < MAX_SCAN_DEPTH {
            scan_client_skill_tree(
                &entry_path,
                client,
                readonly,
                scope,
                depth + 1,
                visited,
                out,
            );
        }
    }
}

fn build_discovered_location(
    skill_dir: &Path,
    fallback_dir_name: &str,
    client: ClientSource,
    readonly: bool,
    scope: SkillScopeKind,
) -> Option<DiscoveredLocation> {
    let skill_md = skill_dir.join("SKILL.md");
    let (fm_name, fm_desc) = parse_skill_frontmatter(&skill_md).ok()?;
    let raw_name = fm_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_dir_name);

    let mut slug = slugify(raw_name, fallback_dir_name);
    if is_windows_reserved_device_name(&slug) {
        slug = format!("{slug}-skill");
    }
    validate_slug(&slug).ok()?;

    let timestamps = scan_skill_dir_timestamps(skill_dir, &skill_md);
    let (source_url, source_repo) = extract_location_source(skill_dir, &skill_md)
        .map(|(url, repo)| (Some(url), repo))
        .unwrap_or((None, None));

    let subfiles = list_companion_subfile_paths(skill_dir);

    Some(DiscoveredLocation {
        slug,
        display_name: raw_name.to_string(),
        description: fm_desc,
        client,
        dir_path: skill_dir.to_path_buf(),
        display_path: strip_verbatim_prefix(skill_dir),
        readonly,
        scope,
        installed_at: timestamps.installed_at,
        updated_at: timestamps.updated_at,
        source_url,
        source_repo,
        subfiles,
    })
}

fn parse_rfc3339_pair(raw: &str) -> Option<TimestampPair> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let dt = DateTime::parse_from_rfc3339(trimmed)
        .ok()?
        .with_timezone(&Utc);
    Some((dt, trimmed.to_string()))
}

fn system_time_pair(st: SystemTime) -> TimestampPair {
    let dt = DateTime::<Utc>::from(st);
    let formatted = dt.to_rfc3339();
    (dt, formatted)
}

fn collect_lockfile_candidates(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    gemini_root: Option<&Path>,
    codex_home: Option<&Path>,
    claude_home: Option<&Path>,
    t3_skills: &Path,
) -> Vec<PathBuf> {
    fn push_dir(candidates: &mut Vec<PathBuf>, dir: &Path) {
        candidates.push(dir.join(".skill-lock.json"));
        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            candidates.push(parent.join(".skill-lock.json"));
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();

    // Primary shared lockfile: ~/.agents/.skill-lock.json (parent of roots.agents_skills_dir)
    if let Some(ref agents_dir) = roots.agents_skills_dir {
        if let Some(parent) = agents_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            candidates.push(parent.join(".skill-lock.json"));
        }
        candidates.push(agents_dir.join(".skill-lock.json"));
    }

    if let Some(g) = gemini_root {
        push_dir(&mut candidates, &g.join("config").join("skills"));
        candidates.push(g.join(".skill-lock.json"));
    }
    if let Some(ref ag) = roots.antigravity_root {
        push_dir(&mut candidates, &ag.join("skills"));
    }
    if let Some(c) = codex_home {
        push_dir(&mut candidates, &c.join("skills"));
    }
    if let Some(cl) = claude_home {
        push_dir(&mut candidates, &cl.join("skills"));
    }
    push_dir(&mut candidates, t3_skills);
    push_dir(&mut candidates, &data_root.join("ssot").join("skills"));

    let mut seen: HashSet<String> = HashSet::new();
    let mut deduped: Vec<PathBuf> = Vec::new();
    for p in candidates {
        if !p.is_file() {
            continue;
        }
        let key = std::fs::canonicalize(&p)
            .map(|c| normalize_path_key(&strip_verbatim_prefix(&c)))
            .unwrap_or_else(|_| lexical_key(&p));
        if seen.insert(key) {
            deduped.push(p);
        }
    }
    deduped
}

fn load_skill_lockfiles(paths: &[PathBuf]) -> HashMap<String, SkillLockEntry> {
    let mut map: HashMap<String, SkillLockEntry> = HashMap::new();
    for path in paths {
        let Ok(raw) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<RawSkillLockFile>(&raw) else {
            continue;
        };
        for (raw_slug, val) in parsed.skills {
            let Ok(entry) = serde_json::from_value::<RawSkillLockEntry>(val) else {
                continue;
            };
            let is_github_type = entry
                .source_type
                .as_deref()
                .is_none_or(|t| t.trim().is_empty() || t.trim().eq_ignore_ascii_case("github"));

            let resolved_source = entry
                .source_url
                .as_deref()
                .and_then(|u| normalize_skill_source(u, is_github_type, true))
                .or_else(|| {
                    entry
                        .source
                        .as_deref()
                        .and_then(|s| normalize_skill_source(s, is_github_type, true))
                });

            let (source_url, source_repo) = match resolved_source {
                Some((url, repo)) => (Some(url), repo),
                None => (None, None),
            };
            let installed_at = entry.installed_at.as_deref().and_then(parse_rfc3339_pair);
            let updated_at = entry.updated_at.as_deref().and_then(parse_rfc3339_pair);

            let incoming = SkillLockEntry {
                source_url,
                source_repo,
                installed_at,
                updated_at,
            };

            let mut keys = Vec::new();
            let lower_key = raw_slug.trim().to_ascii_lowercase();
            if !lower_key.is_empty() {
                keys.push(lower_key.clone());
            }
            let slug_key = slugify(&raw_slug, &raw_slug);
            if !slug_key.is_empty() && slug_key != lower_key {
                keys.push(slug_key);
            }

            for k in keys {
                merge_lock_entry(map.entry(k).or_default(), &incoming);
            }
        }
    }
    map
}

fn merge_lock_entry(dst: &mut SkillLockEntry, src: &SkillLockEntry) {
    if dst.source_url.is_none() && src.source_url.is_some() {
        dst.source_url = src.source_url.clone();
    }
    if dst.source_repo.is_none() && src.source_repo.is_some() {
        dst.source_repo = src.source_repo.clone();
    }
    if let Some(ref inc) = src.installed_at {
        if dst.installed_at.as_ref().is_none_or(|cur| inc.0 < cur.0) {
            dst.installed_at = Some(inc.clone());
        }
    }
    if let Some(ref inc) = src.updated_at {
        if dst.updated_at.as_ref().is_none_or(|cur| inc.0 > cur.0) {
            dst.updated_at = Some(inc.clone());
        }
    }
}

fn extract_github_owner_repo_lenient(raw: &str, allow_bare_owner_repo: bool) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''));
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("git+")
        .or_else(|| trimmed.strip_prefix("GIT+"))
        .unwrap_or(trimmed);

    if let Some(repo) = parse_github_owner_repo(stripped) {
        return Some(repo);
    }

    // Handle full GitHub URLs with extra path segments (e.g. /tree/main/skills/foo)
    let lower = stripped.to_ascii_lowercase();
    if let Some(idx) = lower.find("github.com/") {
        let after_host = &stripped[idx + "github.com/".len()..];
        let path_only = after_host
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('/');
        let mut parts = path_only.split('/').filter(|seg| !seg.is_empty());
        let owner = parts.next()?.trim();
        let raw_repo = parts.next()?.trim();
        let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
        let candidate = format!("https://github.com/{owner}/{repo}");
        if let Some(owner_repo) = parse_github_owner_repo(&candidate) {
            return Some(owner_repo);
        }
    }

    // Handle "github:owner/repo" shorthand (e.g. package.json)
    if lower.starts_with("github:") {
        let rest = &stripped["github:".len()..];
        let path_only = rest
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('/');
        let mut parts = path_only.split('/').filter(|seg| !seg.is_empty());
        let owner = parts.next()?.trim();
        let raw_repo = parts.next()?.trim();
        let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
        let candidate = format!("https://github.com/{owner}/{repo}");
        if let Some(owner_repo) = parse_github_owner_repo(&candidate) {
            return Some(owner_repo);
        }
    }

    // Handle bare "owner/repo" (e.g. lockfile "source": "owner/repo")
    if allow_bare_owner_repo && !stripped.contains("://") && !stripped.contains(':') {
        let raw_clean = stripped
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('/');
        let clean = raw_clean.strip_suffix(".git").unwrap_or(raw_clean);
        let candidate = format!("https://github.com/{clean}");
        if let Some(owner_repo) = parse_github_owner_repo(&candidate) {
            return Some(owner_repo);
        }
    }

    None
}

fn normalize_skill_source(
    raw: &str,
    allow_bare_owner_repo: bool,
    allow_non_github_http: bool,
) -> Option<(String, Option<String>)> {
    if let Some(owner_repo) = extract_github_owner_repo_lenient(raw, allow_bare_owner_repo) {
        return Some((format!("https://github.com/{owner_repo}"), Some(owner_repo)));
    }
    if allow_non_github_http {
        let trimmed = raw
            .trim()
            .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''));
        let stripped = trimmed
            .strip_prefix("git+")
            .or_else(|| trimmed.strip_prefix("GIT+"))
            .unwrap_or(trimmed);
        let lower = stripped.to_ascii_lowercase();
        if (lower.starts_with("https://") || lower.starts_with("http://"))
            && !stripped.chars().any(char::is_whitespace)
        {
            let trimmed_slash = stripped.trim_end_matches('/');
            let clean = trimmed_slash.strip_suffix(".git").unwrap_or(trimmed_slash);
            if clean.len() > "https://".len() {
                return Some((clean.to_string(), None));
            }
        }
    }
    None
}

fn extract_location_source(skill_dir: &Path, skill_md: &Path) -> Option<(String, Option<String>)> {
    extract_frontmatter_github_source(skill_md)
        .or_else(|| extract_json_file_source(skill_dir))
        .or_else(|| extract_git_config_source(skill_dir))
}

fn unquote_yaml_value(val: &str) -> String {
    if let Some(inner) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner
            .replace(r#"\""#, "\"")
            .replace(r"\\", "\\")
            .replace(r"\n", "\n");
    }
    if let Some(inner) = val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    val.to_string()
}

fn extract_frontmatter_github_source(skill_md_path: &Path) -> Option<(String, Option<String>)> {
    let raw_bytes = std::fs::read(skill_md_path).ok()?;
    let raw_text = String::from_utf8_lossy(&raw_bytes);
    let text = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);

    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let first_non_empty = lines.iter().position(|l| !l.trim().is_empty())?;
    if lines[first_non_empty].trim() != "---" {
        return None;
    }
    let end_idx = lines
        .iter()
        .enumerate()
        .skip(first_non_empty + 1)
        .find(|(_, l)| matches!(l.trim(), "---" | "..."))
        .map(|(i, _)| i)?;

    let mut kv: HashMap<String, String> = HashMap::new();
    let mut in_metadata = false;
    for line in &lines[first_non_empty + 1..end_idx] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        if !is_indented {
            in_metadata = false;
            if let Some((k_raw, v_raw)) = line.split_once(':') {
                let key = k_raw.trim().to_ascii_lowercase();
                let val = v_raw.trim();
                if key == "metadata" && val.is_empty() {
                    in_metadata = true;
                    continue;
                }
                let unquoted = unquote_yaml_value(val);
                if !unquoted.is_empty() {
                    kv.insert(key, unquoted);
                }
            }
        } else if in_metadata {
            if let Some((k_raw, v_raw)) = trimmed.split_once(':') {
                let key = k_raw.trim().to_ascii_lowercase();
                let unquoted = unquote_yaml_value(v_raw.trim());
                if !unquoted.is_empty() {
                    kv.entry(key).or_insert(unquoted);
                }
            }
        }
    }

    const PRIORITY_KEYS: [(&str, bool); 8] = [
        ("source_url", true),
        ("source-url", true),
        ("repository", true),
        ("repo", true),
        ("github", true),
        ("source", true),
        ("homepage", false),
        ("url", false),
    ];
    for (key, allow_bare) in PRIORITY_KEYS {
        if let Some(val) = kv.get(key) {
            if let Some(found) = normalize_skill_source(val, allow_bare, false) {
                return Some(found);
            }
        }
    }
    None
}

fn extract_json_field_source(
    val: &serde_json::Value,
    allow_bare: bool,
    allow_non_github_http: bool,
) -> Option<(String, Option<String>)> {
    if let Some(s) = val.as_str() {
        return normalize_skill_source(s, allow_bare, allow_non_github_http);
    }
    if let Some(obj) = val.as_object() {
        if let Some(url) = obj.get("url").and_then(serde_json::Value::as_str) {
            return normalize_skill_source(url, allow_bare, allow_non_github_http);
        }
    }
    None
}

fn extract_json_file_source(skill_dir: &Path) -> Option<(String, Option<String>)> {
    for filename in [".skill-source.json", "source.json"] {
        let path = skill_dir.join(filename);
        if !path.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(obj) = json.as_object() else {
            continue;
        };
        const KEYS: [(&str, bool, bool); 8] = [
            ("sourceUrl", true, true),
            ("source_url", true, true),
            ("repository", true, false),
            ("repo", true, false),
            ("github", true, false),
            ("source", true, false),
            ("url", false, false),
            ("homepage", false, false),
        ];
        for (key, allow_bare, allow_non_github) in KEYS {
            if let Some(v) = obj.get(key) {
                if let Some(found) = extract_json_field_source(v, allow_bare, allow_non_github) {
                    return Some(found);
                }
            }
        }
    }

    let pkg_path = skill_dir.join("package.json");
    if pkg_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&pkg_path) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(obj) = json.as_object() {
                    if let Some(repo_val) = obj.get("repository") {
                        if let Some(found) = extract_json_field_source(repo_val, true, false) {
                            return Some(found);
                        }
                    }
                    if let Some(hp_val) = obj.get("homepage") {
                        if let Some(found) = extract_json_field_source(hp_val, false, false) {
                            return Some(found);
                        }
                    }
                }
            }
        }
    }

    None
}

fn extract_git_config_source(skill_dir: &Path) -> Option<(String, Option<String>)> {
    let mut cur: Option<&Path> = Some(skill_dir);
    for _ in 0..3 {
        let dir = cur?;
        let git_config = dir.join(".git").join("config");
        if git_config.is_file() {
            if let Ok(text) = std::fs::read_to_string(&git_config) {
                if let Some(origin_url) = parse_git_config_origin_url(&text) {
                    if let Some(owner_repo) = parse_github_owner_repo(&origin_url) {
                        let url = format!("https://github.com/{owner_repo}");
                        return Some((url, Some(owner_repo)));
                    }
                }
            }
        }
        cur = dir.parent();
    }
    None
}

fn parse_git_config_origin_url(config_text: &str) -> Option<String> {
    let mut in_origin = false;
    for raw_line in config_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_origin = section.trim().eq_ignore_ascii_case(r#"remote "origin""#);
            continue;
        }
        if in_origin {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case("url") {
                    let url = v.trim();
                    if !url.is_empty() {
                        return Some(url.to_string());
                    }
                }
            }
        }
    }
    None
}

fn scan_skill_dir_timestamps(skill_dir: &Path, skill_md: &Path) -> SkillTimestamps {
    let mut min_mtime: Option<SystemTime> = None;
    let mut max_mtime: Option<SystemTime> = None;
    collect_dir_mtimes(skill_dir, 0, &mut min_mtime, &mut max_mtime);

    if max_mtime.is_none() {
        if let Ok(m) = std::fs::metadata(skill_md).and_then(|meta| meta.modified()) {
            min_mtime = Some(m);
            max_mtime = Some(m);
        }
    }

    let mut created_candidates: Vec<SystemTime> = Vec::new();
    if let Ok(t) = std::fs::metadata(skill_dir).and_then(|m| m.created()) {
        created_candidates.push(t);
    }
    if let Ok(t) = std::fs::metadata(skill_md).and_then(|m| m.created()) {
        created_candidates.push(t);
    }
    let fs_installed_st = created_candidates.into_iter().min().or(min_mtime);

    SkillTimestamps {
        installed_at: fs_installed_st.map(system_time_pair),
        updated_at: max_mtime.map(system_time_pair),
    }
}

fn collect_dir_mtimes(
    dir: &Path,
    depth: usize,
    min_mtime: &mut Option<SystemTime>,
    max_mtime: &mut Option<SystemTime>,
) {
    if depth > 5 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == ".git" || name == "node_modules" || name == "__pycache__" {
            continue;
        }
        let Ok(smeta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_reparse_or_symlink(&smeta) {
            continue;
        }
        if smeta.is_dir() {
            collect_dir_mtimes(&path, depth + 1, min_mtime, max_mtime);
        } else if smeta.is_file() {
            if let Ok(m) = smeta.modified() {
                *min_mtime = Some(match *min_mtime {
                    Some(cur) if cur <= m => cur,
                    _ => m,
                });
                *max_mtime = Some(match *max_mtime {
                    Some(cur) if cur >= m => cur,
                    _ => m,
                });
            }
        }
    }
}

fn list_companion_subfile_paths(skill_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for &sub in &ALLOWED_COMPANION_DIRS {
        let base = skill_dir.join(sub);
        if !base.is_dir() {
            continue;
        }
        collect_rel_files_recursive(skill_dir, &base, 0, &mut out);
    }
    out.sort();
    out
}

fn collect_rel_files_recursive(root: &Path, cur: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(cur) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name == "__pycache__" || name == "node_modules" {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            collect_rel_files_recursive(root, &p, depth + 1, out);
        } else if meta.is_file() {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

fn inspect_subfiles_with_preview(skill_dir: &Path) -> Vec<SkillSubfileDto> {
    let rel_paths = list_companion_subfile_paths(skill_dir);
    let mut out = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        let full = skill_dir.join(&rel);
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        let size_bytes = meta.len();
        let content = if size_bytes <= MAX_SUBFILE_PREVIEW_BYTES {
            std::fs::read(&full).ok().and_then(|bytes| {
                if bytes.contains(&0) {
                    None
                } else {
                    String::from_utf8(bytes).ok()
                }
            })
        } else {
            None
        };
        out.push(SkillSubfileDto {
            rel_path: rel,
            size_bytes,
            content,
        });
    }
    out
}

pub(crate) fn select_preferred_location(
    locs: &[DiscoveredLocation],
    requested_client: Option<ClientSource>,
) -> Option<&DiscoveredLocation> {
    if let Some(c) = requested_client {
        if let Some(writable) = locs.iter().find(|l| l.client == c && !l.readonly) {
            return Some(writable);
        }
        if let Some(any_for_c) = locs.iter().find(|l| l.client == c) {
            return Some(any_for_c);
        }
    }
    locs.iter()
        .find(|l| is_primary_client(l.client) && !l.readonly)
        .or_else(|| locs.iter().find(|l| is_primary_client(l.client)))
        .or_else(|| locs.first())
}

fn select_sync_source_location(
    locs: &[DiscoveredLocation],
    source_client: Option<ClientSource>,
) -> Option<&DiscoveredLocation> {
    if let Some(sc) = source_client {
        return locs
            .iter()
            .find(|l| l.client == sc && !l.readonly)
            .or_else(|| locs.iter().find(|l| l.client == sc));
    }
    locs.iter()
        .find(|l| is_primary_client(l.client) && !l.readonly)
        .or_else(|| locs.iter().find(|l| !l.readonly))
        .or_else(|| locs.first())
}

pub(crate) fn parse_skill_document(
    skill_md_path: &Path,
) -> WpResult<(Option<String>, String, String, String, bool)> {
    let raw_bytes = std::fs::read(skill_md_path)?;
    let raw_lossy = String::from_utf8_lossy(&raw_bytes).into_owned();
    let text = raw_lossy
        .strip_prefix('\u{feff}')
        .unwrap_or(&raw_lossy)
        .to_string();

    let (fm_name, fm_desc) = parse_skill_frontmatter(skill_md_path)?;

    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut body_markdown = normalized.clone();
    let mut has_delimiters = false;

    if let Some(first_idx) = lines.iter().position(|l| !l.trim().is_empty()) {
        if lines[first_idx].trim() == "---" {
            if let Some(end_idx) = lines
                .iter()
                .enumerate()
                .skip(first_idx + 1)
                .find(|(_, l)| matches!(l.trim(), "---" | "..."))
                .map(|(i, _)| i)
            {
                has_delimiters = true;
                let after = lines[end_idx + 1..].join("\n");
                body_markdown = after.trim_start_matches('\n').to_string();
            }
        }
    }

    let frontmatter_valid = has_delimiters
        && fm_name.as_deref().is_some_and(|n| !n.trim().is_empty())
        && !fm_desc.trim().is_empty();

    Ok((fm_name, fm_desc, body_markdown, text, frontmatter_valid))
}

pub fn render_official_skill_md(
    slug: &str,
    name: &str,
    description: &str,
    body_markdown: &str,
) -> String {
    let clean_name = {
        let t = name.trim();
        if t.is_empty() {
            slug
        } else {
            t
        }
    };
    let formatted_name = format_yaml_scalar(clean_name);

    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("name: {formatted_name}\n"));
    out.push_str("description: >-\n");
    for line in description.trim().lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.is_empty() {
            out.push('\n');
        } else {
            out.push_str("  ");
            out.push_str(trimmed_end);
            out.push('\n');
        }
    }
    out.push_str("---\n");

    let clean_body = body_markdown.trim_matches(['\r', '\n']);
    if !clean_body.is_empty() {
        out.push('\n');
        out.push_str(&clean_body.replace("\r\n", "\n"));
        out.push('\n');
    }
    out
}

fn format_yaml_scalar(val: &str) -> String {
    let needs_quotes = val.is_empty()
        || val.contains(':')
        || val.contains('#')
        || val.contains('"')
        || val.contains('\'')
        || val.contains('\n')
        || val.starts_with([
            '-', '?', '[', ']', '{', '}', '&', '*', '!', '|', '>', '%', '@', '`',
        ]);
    if needs_quotes {
        let escaped = val
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', " ");
        format!("\"{escaped}\"")
    } else {
        val.to_string()
    }
}

fn normalize_primary_targets(raw: &[ClientSource]) -> WpResult<Vec<ClientSource>> {
    if raw.is_empty() {
        return Err(WpError::Validation(
            "target_clients must specify at least one client".to_string(),
        ));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &c in raw {
        validate_primary_client(c)?;
        if seen.insert(c) {
            out.push(c);
        }
    }
    Ok(out)
}

fn validate_extra_files(extras: &[ExtraSkillFileInput]) -> WpResult<Vec<(PathBuf, String)>> {
    let mut out = Vec::with_capacity(extras.len());
    let mut seen = HashSet::new();
    for item in extras {
        let rel = validate_extra_rel_path(&item.rel_path)?;
        let key = rel.to_string_lossy().to_ascii_lowercase();
        if !seen.insert(key) {
            return Err(WpError::Validation(format!(
                "duplicate extra_files path '{}'",
                item.rel_path
            )));
        }
        out.push((rel, item.content.clone()));
    }
    Ok(out)
}

fn validate_extra_rel_path(raw: &str) -> WpResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains(':') {
        return Err(WpError::PathSafety(format!(
            "invalid companion file path '{raw}'"
        )));
    }
    let slash = trimmed.replace('\\', "/");
    if slash.starts_with('/') {
        return Err(WpError::PathSafety(format!(
            "companion file path '{raw}' must be relative"
        )));
    }
    let mut parts: Vec<String> = Vec::new();
    for comp in Path::new(&slash).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    WpError::PathSafety(format!("invalid UTF-8 in companion path '{raw}'"))
                })?;
                if s.is_empty() || s.starts_with('.') {
                    return Err(WpError::PathSafety(format!(
                        "hidden or empty path segment in '{raw}'"
                    )));
                }
                let stem = s.split('.').next().unwrap_or(s);
                if is_windows_reserved_device_name(stem) {
                    return Err(WpError::Validation(format!(
                        "Windows reserved device name in '{raw}'"
                    )));
                }
                parts.push(s.to_string());
            }
            _ => {
                return Err(WpError::PathSafety(format!(
                    "forbidden path traversal in '{raw}'"
                )));
            }
        }
    }
    if parts.len() < 2 || !ALLOWED_COMPANION_DIRS.contains(&parts[0].as_str()) {
        return Err(WpError::PathSafety(format!(
            "companion file '{raw}' must be inside scripts/, references/, examples/, or resources/"
        )));
    }
    let mut buf = PathBuf::new();
    for p in parts {
        buf.push(p);
    }
    Ok(buf)
}

fn validate_bundle_rel_path(raw: &str) -> WpResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains(':') {
        return Err(WpError::PathSafety(format!(
            "invalid skill file path '{raw}'"
        )));
    }
    let slash = trimmed.replace('\\', "/");
    if slash.starts_with('/') {
        return Err(WpError::PathSafety(format!(
            "skill file path '{raw}' must be relative"
        )));
    }
    let mut parts: Vec<String> = Vec::new();
    for comp in Path::new(&slash).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    WpError::PathSafety(format!("invalid UTF-8 in skill path '{raw}'"))
                })?;
                if s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case(".git") {
                    return Err(WpError::PathSafety(format!(
                        "forbidden path segment '{s}' in '{raw}'"
                    )));
                }
                let stem = s.split('.').next().unwrap_or(s);
                if is_windows_reserved_device_name(stem) {
                    return Err(WpError::Validation(format!(
                        "Windows reserved device name in '{raw}'"
                    )));
                }
                parts.push(s.to_string());
            }
            _ => {
                return Err(WpError::PathSafety(format!(
                    "forbidden path traversal in '{raw}'"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(WpError::PathSafety(format!(
            "empty skill file path '{raw}'"
        )));
    }
    let mut buf = PathBuf::new();
    for p in parts {
        buf.push(p);
    }
    Ok(buf)
}

pub fn install_skill_bundle(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: InstallSkillBundleRequest,
) -> WpResult<InstallSkillBundleResponse> {
    const MAX_BUNDLE_FILES: usize = 100;
    const MAX_BUNDLE_BYTES: usize = 5 * 1024 * 1024;

    let clean_slug = req.slug.trim().to_ascii_lowercase();
    validate_slug(&clean_slug)?;
    if is_windows_reserved_device_name(&clean_slug) {
        return Err(WpError::Validation(format!(
            "reserved skill slug '{}'",
            clean_slug
        )));
    }
    if req.files.is_empty() {
        return Err(WpError::Validation(
            "skill bundle must contain at least SKILL.md".to_string(),
        ));
    }
    if req.files.len() > MAX_BUNDLE_FILES {
        return Err(WpError::Validation(format!(
            "skill bundle exceeds max file limit ({MAX_BUNDLE_FILES})"
        )));
    }

    let mut total_bytes: usize = 0;
    let mut validated_files: Vec<(PathBuf, &[u8])> = Vec::with_capacity(req.files.len());
    let mut has_skill_md = false;
    let mut seen_rel = HashSet::new();
    for item in &req.files {
        let rel = validate_bundle_rel_path(&item.rel_path)?;
        let key = rel.to_string_lossy().to_ascii_lowercase();
        if !seen_rel.insert(key.clone()) {
            return Err(WpError::Validation(format!(
                "duplicate file in skill bundle: '{}'",
                item.rel_path
            )));
        }
        if key == "skill.md" {
            has_skill_md = true;
        }
        total_bytes = total_bytes.saturating_add(item.content.len());
        if total_bytes > MAX_BUNDLE_BYTES {
            return Err(WpError::Validation(
                "skill bundle exceeds 5 MiB size limit".to_string(),
            ));
        }
        validated_files.push((rel, item.content.as_slice()));
    }
    if !has_skill_md {
        return Err(WpError::Validation(
            "skill bundle is missing SKILL.md".to_string(),
        ));
    }

    let normalized_clients: Vec<String> = req
        .target_clients
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let normalized_projects: Vec<String> = req
        .target_project_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let adapters =
        crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, roots);

    let mut targets: Vec<(ClientSource, PathBuf)> = Vec::new();
    let mut seen_target_keys: HashSet<String> = HashSet::new();
    let mut push_target = |cs: ClientSource, dir: PathBuf| {
        let key = normalize_path_key(&strip_verbatim_prefix(&dir));
        if seen_target_keys.insert(key) {
            targets.push((cs, dir));
        }
    };

    let scope = if normalized_projects.is_empty() {
        "global".to_string()
    } else {
        "project".to_string()
    };

    if normalized_projects.is_empty() {
        if normalized_clients.is_empty() {
            // Default rule: shared ~/.agents/skills/<slug> + all detected global & custom clients with skills_dir
            if let Some(ref agents_dir) = roots.agents_skills_dir {
                push_target(ClientSource::Codex, agents_dir.join(&clean_slug));
            } else if !roots.use_system_defaults {
                push_target(
                    ClientSource::Codex,
                    data_root
                        .join("isolated_clients")
                        .join(".agents")
                        .join("skills")
                        .join(&clean_slug),
                );
            }
            for adapter in &adapters {
                if !adapter.detected && !adapter.is_custom {
                    continue;
                }
                if let Some(ref sdir) = adapter.skills_dir {
                    let cs = ClientSource::from_db_str(&adapter.id).unwrap_or(ClientSource::Manual);
                    push_target(cs, sdir.join(&clean_slug));
                }
            }
        } else {
            for cid in &normalized_clients {
                let cs = ClientSource::from_db_str(cid).unwrap_or(ClientSource::Manual);
                if let Some(adapter) = adapters.iter().find(|a| a.id.eq_ignore_ascii_case(cid)) {
                    if let Some(ref sdir) = adapter.skills_dir {
                        push_target(cs, sdir.join(&clean_slug));
                        continue;
                    }
                }
                if is_primary_client(cs) {
                    let dir = effective_client_user_skills_dir(data_root, roots, cs)?;
                    push_target(cs, dir.join(&clean_slug));
                } else {
                    return Err(WpError::Validation(format!(
                        "client '{cid}' has no skills_dir configured"
                    )));
                }
            }
        }
    } else {
        for pid in &normalized_projects {
            let local_path_opt: Option<Option<String>> = conn
                .query_row(
                    "SELECT local_path FROM projects WHERE id = ?1 OR slug = ?1",
                    [pid],
                    |r| r.get(0),
                )
                .ok();
            let Some(Some(lp)) = local_path_opt else {
                return Err(WpError::Validation(format!(
                    "project '{pid}' has no local workspace path on disk"
                )));
            };
            let proj_root = PathBuf::from(lp.trim());
            if !proj_root.is_dir() {
                return Err(WpError::Validation(format!(
                    "project directory does not exist: '{}'",
                    proj_root.display()
                )));
            }
            push_target(
                ClientSource::Manual,
                proj_root.join(".agents").join("skills").join(&clean_slug),
            );
            for cid in &normalized_clients {
                let cs = ClientSource::from_db_str(cid).unwrap_or(ClientSource::Manual);
                let subrel = crate::client_registry::project_skills_subdir_for_client(cid);
                push_target(cs, proj_root.join(subrel).join(&clean_slug));
            }
        }
    }

    if targets.is_empty() {
        return Err(WpError::Validation(
            "no valid target skill directories resolved".to_string(),
        ));
    }

    // Security check: refuse writing through symlinks/reparse points
    for (_, dir) in &targets {
        if let Some(parent) = dir.parent() {
            if std::fs::symlink_metadata(parent).is_ok_and(|m| is_reparse_or_symlink(&m)) {
                return Err(WpError::PathSafety(format!(
                    "target skills parent is a symlink: '{}'",
                    parent.display()
                )));
            }
        }
        if std::fs::symlink_metadata(dir).is_ok_and(|m| is_reparse_or_symlink(&m)) {
            return Err(WpError::PathSafety(format!(
                "target skill directory is a symlink: '{}'",
                dir.display()
            )));
        }
    }

    let backup_path = backup_skill_dirs(data_root, &clean_slug, "install", &targets)?;

    let now = Utc::now().to_rfc3339();
    let provenance = serde_json::json!({
        "slug": clean_slug,
        "source_label": req.source_label,
        "source_repo": req.source_repo,
        "source_url": req.source_url,
        "installed_at": now,
    });
    let provenance_bytes = serde_json::to_vec_pretty(&provenance).unwrap_or_default();

    let mut written_paths = Vec::with_capacity(targets.len());
    for (_, dir) in &targets {
        if dir.is_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
        std::fs::create_dir_all(dir)?;
        for (rel, content) in &validated_files {
            let dst = dir.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dst, content)?;
        }
        if !provenance_bytes.is_empty() {
            let _ = std::fs::write(dir.join(".skill-source.json"), &provenance_bytes);
        }
        written_paths.push(strip_verbatim_prefix(dir));
    }

    Ok(InstallSkillBundleResponse {
        slug: clean_slug,
        scope,
        target_clients: normalized_clients,
        target_project_ids: normalized_projects,
        written_paths,
        backup_path,
    })
}

fn resolve_upsert_target_dir(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client: ClientSource,
    slug: &str,
) -> WpResult<PathBuf> {
    let primary_user_dir = effective_client_user_skills_dir(data_root, roots, client)?.join(slug);
    if client == ClientSource::Codex && !primary_user_dir.exists() {
        if let Some(ref agents_dir) = roots.agents_skills_dir {
            let shared_candidate = agents_dir.join(slug);
            if shared_candidate.join("SKILL.md").is_file() {
                return Ok(shared_candidate);
            }
        }
    }
    Ok(primary_user_dir)
}

fn parse_clients_csv(raw: &str) -> WpResult<Vec<ClientSource>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for token in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = token.to_ascii_lowercase();
        let cs = match lower.as_str() {
            "chatgpt" => Some(ClientSource::Codex),
            other => ClientSource::from_db_str(other),
        }
        .ok_or_else(|| WpError::PathSafety(format!("unknown client '{token}'")))?;
        validate_primary_client(cs).map_err(|e| WpError::PathSafety(e.to_string()))?;
        if seen.insert(cs) {
            out.push(cs);
        }
    }
    Ok(out)
}

fn validate_deletable_skill_dir(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    client: ClientSource,
    dir_path: &Path,
) -> WpResult<()> {
    let mut allowed_bases: Vec<PathBuf> =
        vec![effective_client_user_skills_dir(data_root, roots, client)?];
    if client == ClientSource::Antigravity {
        if let Some(ref ag) = roots.antigravity_root {
            allowed_bases.push(ag.join("skills"));
        }
    }
    if client == ClientSource::Codex {
        if let Some(ref agents) = roots.agents_skills_dir {
            allowed_bases.push(agents.clone());
        }
    }

    // Check lexical containment (important when dir_path is a junction inside ~/.claude/skills!)
    let dir_lex = lexical_key(dir_path);
    let inside_allowed = allowed_bases.iter().any(|base| {
        let base_lex = lexical_key(base);
        !base_lex.is_empty()
            && dir_lex != base_lex
            && path_starts_with_boundary(&dir_lex, &base_lex)
    });
    if !inside_allowed {
        return Err(WpError::PathSafety(format!(
            "refusing to delete skill path '{}' outside user skills root",
            dir_path.display()
        )));
    }

    // Never allow deleting anything inside .system or plugins
    let slash_lower = strip_verbatim_prefix(dir_path)
        .replace('\\', "/")
        .to_ascii_lowercase();
    if slash_lower.contains("/.system/") || slash_lower.contains("/plugins/") {
        return Err(WpError::PathSafety(format!(
            "refusing to delete read-only builtin or plugin path '{}'",
            dir_path.display()
        )));
    }
    Ok(())
}

fn lexical_key(p: &Path) -> String {
    let mut s = strip_verbatim_prefix(p);
    if cfg!(windows) {
        s = s.replace('/', "\\").to_lowercase();
    }
    while s.len() > 1 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    s
}

fn dir_stats_and_sha256(dir: &Path) -> (usize, String) {
    let mut files: Vec<(String, PathBuf)> = WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let rel = e.path().strip_prefix(dir).ok()?;
            Some((
                rel.to_string_lossy().replace('\\', "/"),
                e.path().to_path_buf(),
            ))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    for (rel, path) in &files {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        if let Ok(bytes) = std::fs::read(path) {
            hasher.update(&bytes);
        }
        hasher.update(b"\0");
    }
    (files.len(), hex::encode(hasher.finalize()))
}

fn backup_skill_dirs(
    data_root: &Path,
    slug: &str,
    operation: &str,
    targets: &[(ClientSource, PathBuf)],
) -> WpResult<Option<String>> {
    let existing: Vec<&(ClientSource, PathBuf)> = targets
        .iter()
        .filter(|(_, p)| std::fs::symlink_metadata(p).is_ok())
        .collect();
    if existing.is_empty() {
        return Ok(None);
    }

    let now = Utc::now();
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let short_id = &Uuid::new_v4().to_string()[..8];
    let backup_id = format!("{stamp}_{operation}_{slug}_{short_id}");
    let batch_dir = data_root.join("backups").join("skills").join(&backup_id);
    std::fs::create_dir_all(&batch_dir)?;

    let mut client_entries = Vec::new();
    for (idx, (client, src_dir)) in existing.iter().enumerate() {
        if std::fs::metadata(src_dir).is_ok_and(|m| m.is_dir()) {
            let subdir = format!("{idx:02}_{}", client.as_str());
            let dst_bak = batch_dir.join(&subdir);
            let mut active = HashSet::new();
            if let Ok(canon) = std::fs::canonicalize(src_dir) {
                active.insert(normalize_path_key(&strip_verbatim_prefix(&canon)));
            }
            copy_dir_backup_no_reparse(src_dir, &dst_bak, &mut active)?;
            let (file_count, sha256) = dir_stats_and_sha256(&dst_bak);
            client_entries.push(SkillBackupClientEntry {
                client: *client,
                subdir,
                source_path: strip_verbatim_prefix(src_dir),
                file_count,
                sha256,
            });
        }
    }

    let manifest = SkillBackupManifestDto {
        backup_id,
        slug: slug.to_string(),
        operation: operation.to_string(),
        created_at: now.to_rfc3339(),
        clients: client_entries,
    };
    if let Ok(json_str) = serde_json::to_string_pretty(&manifest) {
        let _ = atomic_write(&batch_dir.join("manifest.json"), &json_str);
    }

    Ok(Some(strip_verbatim_prefix(&batch_dir)))
}

fn materialize_junction_in_place(data_root: &Path, junction_path: &Path) -> WpResult<()> {
    let canon_target = std::fs::canonicalize(junction_path)?;
    let tmp_root = data_root.join("tmp");
    std::fs::create_dir_all(&tmp_root)?;
    let stage_dir = tmp_root.join(format!("mat-{}", Uuid::new_v4()));
    let mut active = HashSet::new();
    active.insert(normalize_path_key(&strip_verbatim_prefix(&canon_target)));
    if let Err(err) = copy_dir_lossless(&canon_target, &stage_dir, &mut active) {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }
    remove_junction_only(junction_path)?;
    if let Err(err) = rename_dir_with_retry(&stage_dir, junction_path) {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }
    Ok(())
}

fn stage_and_replace_dir(canon_src: &Path, dst_dir: &Path, tmp_root: &Path) -> WpResult<()> {
    if let Some(parent) = dst_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let stage_dir = tmp_root.join(format!("sync-skill-{}", Uuid::new_v4()));
    let mut active = HashSet::new();
    active.insert(normalize_path_key(&strip_verbatim_prefix(canon_src)));
    if let Err(err) = copy_dir_lossless(canon_src, &stage_dir, &mut active) {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }
    if std::fs::symlink_metadata(dst_dir).is_ok() {
        remove_skill_dir_safely(dst_dir)?;
    }
    if let Err(err) = rename_dir_with_retry(&stage_dir, dst_dir) {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }
    Ok(())
}

fn remove_junction_only(path: &Path) -> WpResult<()> {
    // On Windows, directory junctions/symlinks are removed with remove_dir without deleting target contents;
    // on Unix, symlinks to directories are removed with remove_file.
    if std::fs::remove_dir(path).is_ok() {
        return Ok(());
    }
    std::fs::remove_file(path)?;
    Ok(())
}

fn remove_skill_dir_safely(path: &Path) -> WpResult<()> {
    let Ok(smeta) = std::fs::symlink_metadata(path) else {
        return Ok(());
    };
    if is_reparse_or_symlink(&smeta) {
        remove_junction_only(path)
    } else {
        std::fs::remove_dir_all(path)?;
        Ok(())
    }
}

fn sync_copy_to_ssot(
    conn: &Connection,
    data_root: &Path,
    slug: &str,
    description: &str,
    source_client: ClientSource,
    src_dir: &Path,
    ssot_dir: &Path,
) -> WpResult<()> {
    let tmp_root = data_root.join("tmp");
    std::fs::create_dir_all(&tmp_root)?;
    let canon_src = std::fs::canonicalize(src_dir)?;
    let canon_ssot = std::fs::canonicalize(ssot_dir).ok();
    if canon_ssot.as_deref() != Some(canon_src.as_path()) {
        stage_and_replace_dir(&canon_src, ssot_dir, &tmp_root)?;
    }

    let ssot_path = strip_verbatim_prefix(ssot_dir);
    let canonical_origin = strip_verbatim_prefix(&canon_src);
    let now = Utc::now().to_rfc3339();

    execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let db_res = (|| -> WpResult<()> {
        conn.execute(
            "INSERT INTO ssot_skills (
                name, description, source_client, ssot_path, canonical_origin, imported_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(name) DO UPDATE SET
                description = excluded.description,
                source_client = excluded.source_client,
                ssot_path = excluded.ssot_path,
                canonical_origin = excluded.canonical_origin,
                imported_at = excluded.imported_at",
            params![
                slug,
                description,
                source_client.as_str(),
                ssot_path,
                canonical_origin,
                now,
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
    Ok(())
}

fn validate_safe_backup_id(raw: &str) -> WpResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.len() > 180
    {
        return Err(WpError::PathSafety(format!("invalid backup_id '{raw}'")));
    }
    Ok(trimmed.to_string())
}

fn parse_legacy_backup_dir_meta(dir_name: &str, slug: &str) -> Option<(String, String)> {
    let marker = format!("_{slug}_");
    let idx = dir_name.find(&marker)?;
    let prefix = &dir_name[..idx];
    let (stamp, op) = prefix.split_once('_')?;
    Some((stamp.to_string(), op.to_string()))
}

fn discover_backup_client_dirs(batch_dir: &Path) -> Vec<(ClientSource, PathBuf)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(batch_dir) else {
        return out;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some((_, client_str)) = name.split_once('_') {
            if let Some(cs) = ClientSource::from_db_str(client_str) {
                out.push((cs, entry.path()));
            }
        }
    }
    out
}

pub fn list_skill_backups(data_root: &Path, slug: &str) -> WpResult<Vec<SkillBackupItemDto>> {
    validate_slug(slug)?;
    let clean_slug = slug.trim().to_string();
    let root = data_root.join("backups").join("skills");
    if !root.is_dir() {
        return Ok(Vec::new());
    }

    let mut items = Vec::new();
    let Ok(rd) = std::fs::read_dir(&root) else {
        return Ok(Vec::new());
    };
    for entry in rd.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        let manifest_path = dir.join("manifest.json");
        if manifest_path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
                if let Ok(m) = serde_json::from_str::<SkillBackupManifestDto>(&raw) {
                    if m.slug == clean_slug {
                        let clients = m.clients.iter().map(|c| c.client).collect();
                        items.push(SkillBackupItemDto {
                            backup_id: m.backup_id,
                            slug: m.slug,
                            operation: m.operation,
                            created_at: m.created_at,
                            clients,
                            has_manifest: true,
                        });
                        continue;
                    }
                }
            }
        }
        if let Some((created_at, operation)) = parse_legacy_backup_dir_meta(&dir_name, &clean_slug)
        {
            let clients = discover_backup_client_dirs(&dir)
                .into_iter()
                .map(|(cs, _)| cs)
                .collect();
            items.push(SkillBackupItemDto {
                backup_id: dir_name,
                slug: clean_slug.clone(),
                operation,
                created_at,
                clients,
                has_manifest: false,
            });
        }
    }

    items.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.backup_id.cmp(&a.backup_id))
    });
    Ok(items)
}

fn collect_relative_files_map(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    if !dir.is_dir() {
        return map;
    }
    for entry in WalkDir::new(dir).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        if let Ok(rel) = entry.path().strip_prefix(dir) {
            let key = rel.to_string_lossy().replace('\\', "/");
            if let Ok(bytes) = std::fs::read(entry.path()) {
                map.insert(key, bytes);
            }
        }
    }
    map
}

fn resolve_backup_client_subdir(
    data_root: &Path,
    slug: &str,
    backup_id: &str,
    requested_client: Option<ClientSource>,
) -> WpResult<(ClientSource, PathBuf)> {
    validate_slug(slug)?;
    let clean_slug = slug.trim().to_string();
    let safe_id = validate_safe_backup_id(backup_id)?;
    let batch_dir = data_root.join("backups").join("skills").join(&safe_id);
    if !batch_dir.is_dir() {
        return Err(WpError::NotFound(format!(
            "backup '{safe_id}' for skill '{clean_slug}' not found"
        )));
    }

    let manifest_path = batch_dir.join("manifest.json");
    let client_dirs: Vec<(ClientSource, PathBuf)> = if manifest_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
            if let Ok(m) = serde_json::from_str::<SkillBackupManifestDto>(&raw) {
                if m.slug != clean_slug {
                    return Err(WpError::Validation(format!(
                        "backup '{safe_id}' belongs to '{}', not '{clean_slug}'",
                        m.slug
                    )));
                }
                m.clients
                    .into_iter()
                    .map(|c| (c.client, batch_dir.join(c.subdir)))
                    .collect()
            } else {
                discover_backup_client_dirs(&batch_dir)
            }
        } else {
            discover_backup_client_dirs(&batch_dir)
        }
    } else {
        if parse_legacy_backup_dir_meta(&safe_id, &clean_slug).is_none() {
            return Err(WpError::Validation(format!(
                "backup '{safe_id}' does not match skill '{clean_slug}'"
            )));
        }
        discover_backup_client_dirs(&batch_dir)
    };

    if client_dirs.is_empty() {
        return Err(WpError::NotFound(format!(
            "backup '{safe_id}' contains no client skill snapshots"
        )));
    }

    if let Some(wanted) = requested_client {
        client_dirs
            .into_iter()
            .find(|(cs, p)| *cs == wanted && p.is_dir())
            .ok_or_else(|| {
                WpError::NotFound(format!(
                    "backup '{safe_id}' does not contain client '{}'",
                    wanted.as_str()
                ))
            })
    } else {
        Ok(client_dirs.into_iter().next().unwrap())
    }
}

pub fn diff_skill_backup(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    slug: &str,
    backup_id: &str,
    client_opt: Option<ClientSource>,
) -> WpResult<SkillBackupDiffResponse> {
    validate_slug(slug)?;
    let clean_slug = slug.trim().to_string();
    let (client, bak_dir) =
        resolve_backup_client_subdir(data_root, &clean_slug, backup_id, client_opt)?;
    let cur_dir = resolve_upsert_target_dir(data_root, roots, client, &clean_slug)?;

    let bak_skill = std::fs::read_to_string(bak_dir.join("SKILL.md")).unwrap_or_default();
    let cur_skill = std::fs::read_to_string(cur_dir.join("SKILL.md")).unwrap_or_default();
    let unified_diff = TextDiff::from_lines(&bak_skill, &cur_skill)
        .unified_diff()
        .context_radius(3)
        .header("backup/SKILL.md", "current/SKILL.md")
        .to_string();

    let bak_files = collect_relative_files_map(&bak_dir);
    let cur_files = collect_relative_files_map(&cur_dir);
    let mut changed_files = Vec::new();
    for (k, v) in &bak_files {
        if cur_files.get(k) != Some(v) {
            changed_files.push(k.clone());
        }
    }
    for k in cur_files.keys() {
        if !bak_files.contains_key(k) {
            changed_files.push(k.clone());
        }
    }
    changed_files.sort();

    Ok(SkillBackupDiffResponse {
        backup_id: backup_id.trim().to_string(),
        slug: clean_slug,
        client,
        unified_diff,
        changed_files,
    })
}

pub fn restore_skill_backup(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    slug: &str,
    req: RestoreSkillBackupRequest,
) -> WpResult<RestoreSkillBackupResponse> {
    validate_slug(slug)?;
    let clean_slug = slug.trim().to_string();
    let safe_id = validate_safe_backup_id(&req.backup_id)?;
    let targets: Vec<(ClientSource, PathBuf)> = if let Some(cs) = req.client {
        let (c, dir) = resolve_backup_client_subdir(data_root, &clean_slug, &safe_id, Some(cs))?;
        vec![(c, dir)]
    } else {
        let batch_dir = data_root.join("backups").join("skills").join(&safe_id);
        let manifest_path = batch_dir.join("manifest.json");
        let list = if manifest_path.is_file() {
            serde_json::from_str::<SkillBackupManifestDto>(
                &std::fs::read_to_string(&manifest_path).unwrap_or_default(),
            )
            .map(|m| {
                if m.slug == clean_slug {
                    m.clients
                        .into_iter()
                        .map(|c| (c.client, batch_dir.join(c.subdir)))
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                }
            })
            .unwrap_or_default()
        } else {
            discover_backup_client_dirs(&batch_dir)
        };
        if list.is_empty() {
            return Err(WpError::NotFound(format!(
                "backup '{safe_id}' for skill '{clean_slug}' not found"
            )));
        }
        list
    };

    let mut restore_pairs: Vec<(ClientSource, PathBuf, PathBuf)> = Vec::new();
    let mut existing_dsts: Vec<(ClientSource, PathBuf)> = Vec::new();
    for (cs, bak_dir) in targets {
        validate_primary_client(cs)?;
        let dst_dir = resolve_upsert_target_dir(data_root, roots, cs, &clean_slug)?;
        validate_deletable_skill_dir(data_root, roots, cs, &dst_dir)?;
        if std::fs::symlink_metadata(&dst_dir).is_ok() {
            existing_dsts.push((cs, dst_dir.clone()));
        }
        restore_pairs.push((cs, bak_dir, dst_dir));
    }

    let pre_restore_backup_path =
        backup_skill_dirs(data_root, &clean_slug, "pre_restore", &existing_dsts)?;
    let tmp_root = data_root.join("tmp");
    std::fs::create_dir_all(&tmp_root)?;

    let mut restored_clients = Vec::new();
    let mut restored_paths = Vec::new();
    for (cs, bak_dir, dst_dir) in restore_pairs {
        let canon_bak = std::fs::canonicalize(&bak_dir)?;
        stage_and_replace_dir(&canon_bak, &dst_dir, &tmp_root)?;
        restored_clients.push(cs);
        restored_paths.push(strip_verbatim_prefix(&dst_dir));
    }

    Ok(RestoreSkillBackupResponse {
        slug: clean_slug,
        backup_id: safe_id,
        restored_clients,
        restored_paths,
        pre_restore_backup_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn skill_provenance_and_timestamps_from_lockfile_frontmatter_json_and_git() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let clients = tmp.path().join("clients");

        let agents_root = clients.join(".agents");
        let agents_skills = agents_root.join("skills");
        let codex_home = clients.join(".codex");
        let claude_home = clients.join(".claude");
        let gemini_root = clients.join(".gemini");
        std::fs::create_dir_all(&agents_skills).unwrap();
        std::fs::create_dir_all(codex_home.join("skills")).unwrap();
        std::fs::create_dir_all(claude_home.join("skills")).unwrap();
        std::fs::write(claude_home.join("settings.json"), "{}").unwrap();
        std::fs::create_dir_all(gemini_root.join("config").join("skills")).unwrap();

        // 1. Lockfile-backed skill in ~/.agents/skills + ~/.agents/.skill-lock.json (schema v3)
        let locked_dir = agents_skills.join("locked-motion");
        std::fs::create_dir_all(&locked_dir).unwrap();
        std::fs::write(
            locked_dir.join("SKILL.md"),
            "---\nname: locked-motion\ndescription: Skill tracked in lockfile\n---\nBody\n",
        )
        .unwrap();
        std::fs::write(
            agents_root.join(".skill-lock.json"),
            r#"{
  "version": 3,
  "skills": {
    "locked-motion": {
      "source": "acme/agent-skills",
      "sourceType": "github",
      "sourceUrl": "https://github.com/acme/agent-skills.git",
      "installedAt": "2026-10-06T16:57:33.783Z",
      "updatedAt": "2099-01-01T00:00:00.000Z"
    }
  }
}"#,
        )
        .unwrap();

        // 2. Frontmatter-backed GitHub URL (with /tree/main subpath)
        let fm_dir = claude_home.join("skills").join("fm-skill");
        std::fs::create_dir_all(&fm_dir).unwrap();
        std::fs::write(
            fm_dir.join("SKILL.md"),
            "---\nname: fm-skill\ndescription: Frontmatter provenance\nrepository: https://github.com/octo/frontmatter-skills/tree/main/skills/fm-skill\n---\nSteps\n",
        )
        .unwrap();

        // 3. package.json provenance (git+https://...git)
        let pkg_dir = codex_home.join("skills").join("pkg-skill");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("SKILL.md"),
            "---\nname: pkg-skill\ndescription: Package json provenance\n---\nSteps\n",
        )
        .unwrap();
        std::fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"pkg-skill","repository":{"type":"git","url":"git+https://github.com/pkg-org/pkg-skills.git"}}"#,
        )
        .unwrap();

        // 4. Parent .git/config provenance (2 parent directories up: plugin/skills/git-skill)
        let plugin_repo = gemini_root.join("config").join("plugins").join("my-plugin");
        let git_skill_dir = plugin_repo.join("skills").join("git-skill");
        std::fs::create_dir_all(plugin_repo.join(".git")).unwrap();
        std::fs::create_dir_all(&git_skill_dir).unwrap();
        std::fs::write(
            plugin_repo.join(".git").join("config"),
            "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@github.com:git-org/plugin-skills.git\n",
        )
        .unwrap();
        std::fs::write(
            git_skill_dir.join("SKILL.md"),
            "---\nname: git-skill\ndescription: Git config provenance\n---\nSteps\n",
        )
        .unwrap();

        let roots = ResolvedClientRoots {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills),
            gemini_root: Some(gemini_root),
            codex_home: Some(codex_home),
            claude_home: Some(claude_home),
            ..ResolvedClientRoots::default()
        };

        let listed =
            list_workbench_skills(&data_root, &roots, SkillWorkbenchListQuery::default()).unwrap();
        let by_slug = |slug: &str| listed.skills.iter().find(|s| s.slug == slug).unwrap();

        let locked = by_slug("locked-motion");
        assert_eq!(
            locked.installed_at.as_deref(),
            Some("2026-10-06T16:57:33.783Z")
        );
        assert_eq!(
            locked.updated_at.as_deref(),
            Some("2099-01-01T00:00:00.000Z")
        );
        assert_eq!(
            locked.source_url.as_deref(),
            Some("https://github.com/acme/agent-skills")
        );
        assert_eq!(locked.source_repo.as_deref(), Some("acme/agent-skills"));

        let locked_detail = get_workbench_skill_detail(
            &data_root,
            &roots,
            "locked-motion",
            SkillWorkbenchDetailQuery::default(),
        )
        .unwrap();
        assert_eq!(locked_detail.installed_at, locked.installed_at);
        assert_eq!(locked_detail.updated_at, locked.updated_at);
        assert_eq!(locked_detail.source_url, locked.source_url);
        assert_eq!(locked_detail.source_repo, locked.source_repo);

        let fm = by_slug("fm-skill");
        assert_eq!(
            fm.source_url.as_deref(),
            Some("https://github.com/octo/frontmatter-skills")
        );
        assert_eq!(fm.source_repo.as_deref(), Some("octo/frontmatter-skills"));
        assert!(fm.installed_at.is_some());
        assert!(fm.updated_at.is_some());

        let pkg = by_slug("pkg-skill");
        assert_eq!(
            pkg.source_url.as_deref(),
            Some("https://github.com/pkg-org/pkg-skills")
        );
        assert_eq!(pkg.source_repo.as_deref(), Some("pkg-org/pkg-skills"));

        let gs = by_slug("git-skill");
        assert_eq!(
            gs.source_url.as_deref(),
            Some("https://github.com/git-org/plugin-skills")
        );
        assert_eq!(gs.source_repo.as_deref(), Some("git-org/plugin-skills"));
    }

    #[test]
    fn skill_backup_manifest_diff_and_restore_preserves_pre_restore_snapshot() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let clients = tmp.path().join("clients");
        let codex_home = clients.join(".codex");
        let claude_home = clients.join(".claude");
        let agents_skills = clients.join(".agents").join("skills");
        let gemini_root = clients.join(".gemini");
        std::fs::create_dir_all(codex_home.join("skills")).unwrap();
        std::fs::create_dir_all(claude_home.join("skills")).unwrap();
        std::fs::create_dir_all(&agents_skills).unwrap();
        std::fs::create_dir_all(gemini_root.join("config").join("skills")).unwrap();

        let roots = ResolvedClientRoots {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills),
            gemini_root: Some(gemini_root),
            codex_home: Some(codex_home),
            claude_home: Some(claude_home),
            ..Default::default()
        };
        let conn = crate::db::open_connection(&data_root.join("hub.db")).unwrap();

        upsert_workbench_skill(
            &conn,
            &data_root,
            &roots,
            UpsertWorkbenchSkillRequest {
                slug: "demo-restore".to_string(),
                name: "demo-restore".to_string(),
                description: "v1 desc".to_string(),
                body_markdown: "# v1 body\nStep 1\n".to_string(),
                target_clients: vec![ClientSource::Codex],
                extra_files: vec![],
            },
        )
        .unwrap();

        upsert_workbench_skill(
            &conn,
            &data_root,
            &roots,
            UpsertWorkbenchSkillRequest {
                slug: "demo-restore".to_string(),
                name: "demo-restore".to_string(),
                description: "v2 desc".to_string(),
                body_markdown: "# v2 body\nStep 2 changed\n".to_string(),
                target_clients: vec![ClientSource::Codex],
                extra_files: vec![],
            },
        )
        .unwrap();

        let backups = list_skill_backups(&data_root, "demo-restore").unwrap();
        assert_eq!(backups.len(), 1);
        assert!(backups[0].has_manifest);
        assert_eq!(backups[0].clients, vec![ClientSource::Codex]);

        let diff = diff_skill_backup(
            &data_root,
            &roots,
            "demo-restore",
            &backups[0].backup_id,
            Some(ClientSource::Codex),
        )
        .unwrap();
        assert!(diff.unified_diff.contains("v1 body"));
        assert!(diff.unified_diff.contains("v2 body"));

        let restored = restore_skill_backup(
            &data_root,
            &roots,
            "demo-restore",
            RestoreSkillBackupRequest {
                backup_id: backups[0].backup_id.clone(),
                client: Some(ClientSource::Codex),
            },
        )
        .unwrap();
        assert!(restored.pre_restore_backup_path.is_some());

        let cur = get_workbench_skill_detail(
            &data_root,
            &roots,
            "demo-restore",
            SkillWorkbenchDetailQuery {
                client: Some(ClientSource::Codex),
            },
        )
        .unwrap();
        assert!(cur.body_markdown.contains("v1 body"));

        let backups_after = list_skill_backups(&data_root, "demo-restore").unwrap();
        assert_eq!(backups_after.len(), 2);
    }

    #[test]
    fn install_skill_bundle_supports_default_global_project_targeting_security_and_backup() {
        use crate::dto::workbench::InstallSkillFileInput;
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let clients = tmp.path().join("clients");
        let agents_skills = clients.join(".agents").join("skills");
        let codex_home = clients.join(".codex");
        let claude_home = clients.join(".claude");
        std::fs::create_dir_all(&agents_skills).unwrap();
        std::fs::create_dir_all(codex_home.join("skills")).unwrap();
        std::fs::create_dir_all(claude_home.join("skills")).unwrap();
        std::fs::write(claude_home.join("settings.json"), "{}").unwrap();

        let roots = ResolvedClientRoots {
            use_system_defaults: false,
            agents_skills_dir: Some(agents_skills.clone()),
            codex_home: Some(codex_home.clone()),
            claude_home: Some(claude_home.clone()),
            ..Default::default()
        };
        let conn = crate::db::open_connection(&data_root.join("hub.db")).unwrap();

        // 1. Path traversal must be rejected before touching disk
        let bad = install_skill_bundle(
            &conn,
            &data_root,
            &roots,
            InstallSkillBundleRequest {
                slug: "bad-skill".to_string(),
                files: vec![InstallSkillFileInput {
                    rel_path: "../SKILL.md".to_string(),
                    content: b"bad".to_vec(),
                }],
                ..Default::default()
            },
        );
        assert!(bad.is_err());

        // 2. Empty clients & projects defaults to global shared + detected clients
        let res_global = install_skill_bundle(
            &conn,
            &data_root,
            &roots,
            InstallSkillBundleRequest {
                slug: "web-design-helper".to_string(),
                source_label: "vercel-labs/agent-skills".to_string(),
                files: vec![InstallSkillFileInput {
                    rel_path: "SKILL.md".to_string(),
                    content: b"---\nname: web-design-helper\ndescription: v1\n---\n# Body\n"
                        .to_vec(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_global.scope, "global");
        assert!(agents_skills.join("web-design-helper/SKILL.md").is_file());
        assert!(codex_home
            .join("skills/web-design-helper/SKILL.md")
            .is_file());
        assert!(claude_home
            .join("skills/web-design-helper/SKILL.md")
            .is_file());

        // 3. Re-installing creates a backup snapshot
        let res_update = install_skill_bundle(
            &conn,
            &data_root,
            &roots,
            InstallSkillBundleRequest {
                slug: "web-design-helper".to_string(),
                target_clients: vec!["codex".to_string()],
                files: vec![InstallSkillFileInput {
                    rel_path: "SKILL.md".to_string(),
                    content: b"---\nname: web-design-helper\ndescription: v2\n---\n# Updated\n"
                        .to_vec(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(res_update.backup_path.is_some());

        // 4. Targeting a project writes to project `.agents/skills` and client subdir
        let proj_dir = tmp.path().join("my-project");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let proj = crate::projects::create_project(
            &conn,
            &data_root,
            7,
            crate::dto::projects::CreateProjectRequest {
                name: "my-project".to_string(),
                slug: None,
                description: None,
                status: Some(crate::dto::common::ProjectStatus::InProgress),
                next_action: None,
                local_path: Some(proj_dir.to_string_lossy().into_owned()),
                quick_commands: vec![],
            },
        )
        .unwrap();
        let res_proj = install_skill_bundle(
            &conn,
            &data_root,
            &roots,
            InstallSkillBundleRequest {
                slug: "web-design-helper".to_string(),
                target_clients: vec!["claude".to_string()],
                target_project_ids: vec![proj.id],
                files: vec![InstallSkillFileInput {
                    rel_path: "SKILL.md".to_string(),
                    content: b"# Project Skill\n".to_vec(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_proj.scope, "project");
        assert!(proj_dir
            .join(".agents/skills/web-design-helper/SKILL.md")
            .is_file());
        assert!(proj_dir
            .join(".claude/skills/web-design-helper/SKILL.md")
            .is_file());
    }
}
