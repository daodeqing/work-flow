use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use uuid::Uuid;

use crate::config::ResolvedClientRoots;
use crate::db::execute_batch_with_retry;
use crate::dto::common::ClientSource;
use crate::dto::workbench::{
    BatchDeleteSkillFailure, BatchDeleteSkillsRequest, BatchDeleteSkillsResponse,
    DeleteWorkbenchSkillQuery, ExtraSkillFileInput, ManagedSkillDetailDto, ManagedSkillItemDto,
    SkillLocationDto, SkillScopeKind, SkillSubfileDto, SkillWorkbenchDetailQuery,
    SkillWorkbenchListQuery, SkillWorkbenchListResponse, SkillWorkbenchMutationResponse,
    SyncWorkbenchSkillRequest, UpsertWorkbenchSkillRequest,
};
use crate::error::{WpError, WpResult};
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

const ALLOWED_COMPANION_DIRS: [&str; 4] = ["scripts", "references", "examples", "resources"];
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
    roots
        .t3_export_dir
        .clone()
        .unwrap_or_else(|| data_root.join("exports").join("t3"))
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

#[derive(Debug, Clone)]
struct DiscoveredLocation {
    slug: String,
    display_name: String,
    description: String,
    client: ClientSource,
    dir_path: PathBuf,
    display_path: String,
    readonly: bool,
    scope: SkillScopeKind,
    updated_at: Option<String>,
    subfiles: Vec<String>,
}

#[derive(Debug, Clone)]
struct WorkbenchSkillInternal {
    dto: ManagedSkillItemDto,
    raw_locations: Vec<DiscoveredLocation>,
}

pub fn list_workbench_skills(
    data_root: &Path,
    roots: &ResolvedClientRoots,
    query: SkillWorkbenchListQuery,
) -> WpResult<SkillWorkbenchListResponse> {
    if let Some(c) = query.client {
        validate_primary_client(c)?;
    }

    let all_items = collect_workbench_items(data_root, roots);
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

fn collect_workbench_items(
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
                .filter(|l| is_primary_client(l.client))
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

        let latest_updated_at = visible_locs
            .iter()
            .filter_map(|l| l.updated_at.as_ref())
            .max()
            .cloned();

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
            updated_at: latest_updated_at,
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

    let updated_at = std::fs::metadata(&skill_md)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339());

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
        updated_at,
        subfiles,
    })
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

fn select_preferred_location(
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

fn parse_skill_document(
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

    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let short_id = &Uuid::new_v4().to_string()[..8];
    let batch_dir = data_root
        .join("backups")
        .join("skills")
        .join(format!("{stamp}_{operation}_{slug}_{short_id}"));
    std::fs::create_dir_all(&batch_dir)?;

    for (idx, (client, src_dir)) in existing.iter().enumerate() {
        if std::fs::metadata(src_dir).is_ok_and(|m| m.is_dir()) {
            let dst_bak = batch_dir.join(format!("{idx:02}_{}", client.as_str()));
            let mut active = HashSet::new();
            if let Ok(canon) = std::fs::canonicalize(src_dir) {
                active.insert(normalize_path_key(&strip_verbatim_prefix(&canon)));
            }
            copy_dir_backup_no_reparse(src_dir, &dst_bak, &mut active)?;
        }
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
