use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::path_or_ancestor_is_non_dir;
use crate::db::execute_batch_with_retry;
use crate::dto::context::{
    KnowledgeSourceFile, PromoteKnowledgeRequest, PromoteKnowledgeResponse, PromotionTargetKind,
};
use crate::error::{WpError, WpResult};
use crate::handoffs::sanitize_single_line;
use crate::projects::resolve_project;
use crate::sync::managed_block::validate_no_managed_markers;
use crate::workspace::{atomic_write, slugify, validate_slug};

fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn promote_knowledge(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    project_id_or_slug: &str,
    req: PromoteKnowledgeRequest,
) -> WpResult<PromoteKnowledgeResponse> {
    let project = resolve_project(conn, stale_threshold_days, project_id_or_slug)?;
    let entry_body = req.entry_text.trim().to_string();
    if entry_body.is_empty() {
        return Err(WpError::Validation(
            "entry_text cannot be empty".to_string(),
        ));
    }

    let promoted_title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| derive_title(&entry_body));

    if req.target_kind == PromotionTargetKind::GlobalRule {
        validate_no_managed_markers(&promoted_title, "promoted global rule title")?;
        validate_no_managed_markers(&entry_body, "promoted global rule body")?;
    }

    let normalized_for_hash = format!("{promoted_title}\n{entry_body}");
    let mut hasher = Sha256::new();
    hasher.update(normalized_for_hash.as_bytes());
    let entry_hash = hex::encode(hasher.finalize());

    let (target_type, target_name, target_path) = match req.target_kind {
        PromotionTargetKind::GlobalRule => {
            let hash_suffix = &entry_hash[..8];
            let base = slugify(&promoted_title, hash_suffix);
            let max_base_len = 64 - 1 - hash_suffix.len();
            let mut prefix = if base.len() > max_base_len {
                base[..max_base_len].to_string()
            } else {
                base
            };
            while prefix.ends_with('-') {
                prefix.pop();
            }
            let rule_id = if prefix.is_empty() {
                format!("rule-{hash_suffix}")
            } else {
                format!("{prefix}-{hash_suffix}")
            };
            validate_slug(&rule_id)?;
            let path = data_root.join("ssot").join("global_rules.md");
            ("global_rule", rule_id, path)
        }
        PromotionTargetKind::Skill => {
            let raw_name = req
                .skill_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    WpError::Validation(
                        "skill_name is required when promoting to a skill".to_string(),
                    )
                })?;
            validate_slug(raw_name)?;
            let path = data_root
                .join("ssot")
                .join("skills")
                .join(raw_name)
                .join("SKILL.md");
            ("skill", raw_name.to_string(), path)
        }
    };

    let source_file_name = match req.source_file {
        KnowledgeSourceFile::Memory => "MEMORY.md",
        KnowledgeSourceFile::Decisions => "DECISIONS.md",
    };

    execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<PromoteKnowledgeResponse> {
        // Dedup check inside IMMEDIATE transaction to serialize concurrent promotions
        if let Some((existing_path, existing_title)) = conn
            .query_row(
                "SELECT target_path, source_entry_title
                 FROM knowledge_promotions
                 WHERE entry_hash = ?1 AND target_type = ?2 AND target_name = ?3",
                params![entry_hash, target_type, target_name],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        {
            match req.target_kind {
                PromotionTargetKind::Skill => {
                    if target_path
                        .parent()
                        .is_some_and(path_or_ancestor_is_non_dir)
                    {
                        return Err(WpError::Conflict(format!(
                            "SSOT skill '{target_name}' path '{}' is blocked by a non-directory entry",
                            target_path.display()
                        )));
                    }
                    match std::fs::symlink_metadata(&target_path) {
                        Ok(smeta) => {
                            if !smeta.is_file() || is_reparse_or_symlink(&smeta) {
                                return Err(WpError::Conflict(format!(
                                    "SSOT skill '{target_name}' path '{}' is blocked by a link or non-regular file",
                                    target_path.display()
                                )));
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                            let content = format_skill_markdown(
                                &target_name,
                                &promoted_title,
                                &project.slug,
                                &entry_body,
                            )?;
                            atomic_write(&target_path, &content)?;
                            return Ok(PromoteKnowledgeResponse {
                                target_path: target_path.to_string_lossy().into_owned(),
                                promoted_title: existing_title,
                                synced_targets: Vec::new(),
                                sync_recommended: true,
                                deduplicated: false,
                            });
                        }
                        Err(err) => return Err(err.into()),
                    }
                }
                PromotionTargetKind::GlobalRule => {
                    if target_path
                        .parent()
                        .is_some_and(path_or_ancestor_is_non_dir)
                    {
                        return Err(WpError::Conflict(format!(
                            "SSOT global_rules path '{}' is blocked by a non-directory entry",
                            target_path.display()
                        )));
                    }
                    let rule_marker = format!("<!-- wp:rule id=\"{target_name}\"");
                    let has_rule = match std::fs::symlink_metadata(&target_path) {
                        Ok(smeta) => {
                            if !smeta.is_file() || is_reparse_or_symlink(&smeta) {
                                return Err(WpError::Conflict(format!(
                                    "SSOT global_rules path '{}' is blocked by a link or non-regular file",
                                    target_path.display()
                                )));
                            }
                            std::fs::read_to_string(&target_path)
                                .map(|s| s.contains(&rule_marker))
                                .unwrap_or(false)
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                        Err(err) => return Err(err.into()),
                    };
                    if !has_rule {
                        upsert_global_rule(
                            &target_path,
                            &target_name,
                            &project.slug,
                            source_file_name,
                            &promoted_title,
                            &entry_body,
                        )?;
                        return Ok(PromoteKnowledgeResponse {
                            target_path: target_path.to_string_lossy().into_owned(),
                            promoted_title: existing_title,
                            synced_targets: Vec::new(),
                            sync_recommended: true,
                            deduplicated: false,
                        });
                    }
                }
            }
            return Ok(PromoteKnowledgeResponse {
                target_path: existing_path,
                promoted_title: existing_title,
                synced_targets: Vec::new(),
                sync_recommended: req.trigger_sync,
                deduplicated: true,
            });
        }

        if req.target_kind == PromotionTargetKind::Skill {
            let promo_collision = conn
                .query_row(
                    "SELECT 1 FROM knowledge_promotions
                     WHERE target_type = 'skill' AND target_name = ?1
                     LIMIT 1",
                    params![target_name],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            let ssot_skill_collision = conn
                .query_row(
                    "SELECT 1 FROM ssot_skills WHERE name = ?1 LIMIT 1",
                    params![target_name],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            let disk_collision = target_path.exists()
                || target_path.symlink_metadata().is_ok()
                || target_path.parent().is_some_and(|p| {
                    p.is_file()
                        || p.symlink_metadata().is_ok_and(|m| !m.is_dir())
                        || p.join("SKILL.md").exists()
                });

            if promo_collision || ssot_skill_collision || disk_collision {
                return Err(WpError::Conflict(format!(
                    "SSOT skill '{target_name}' already exists at '{}'; choose a distinct skill_name",
                    target_path.display()
                )));
            }
        }

        match req.target_kind {
            PromotionTargetKind::GlobalRule => {
                upsert_global_rule(
                    &target_path,
                    &target_name,
                    &project.slug,
                    source_file_name,
                    &promoted_title,
                    &entry_body,
                )?;
            }
            PromotionTargetKind::Skill => {
                let content = format_skill_markdown(
                    &target_name,
                    &promoted_title,
                    &project.slug,
                    &entry_body,
                )?;
                atomic_write(&target_path, &content)?;
            }
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let target_path_str = target_path.to_string_lossy().into_owned();
        conn.execute(
            "INSERT INTO knowledge_promotions (
                id, project_id, source_file, source_entry_title, source_entry_body,
                target_type, target_name, target_path, entry_hash, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                project.id,
                source_file_name,
                promoted_title,
                entry_body,
                target_type,
                target_name,
                target_path_str,
                entry_hash,
                now,
            ],
        )?;

        Ok(PromoteKnowledgeResponse {
            target_path: target_path_str,
            promoted_title,
            synced_targets: Vec::new(),
            sync_recommended: true,
            deduplicated: false,
        })
    })();

    match res {
        Ok(resp) => {
            conn.execute_batch("COMMIT;")?;
            Ok(resp)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

fn upsert_global_rule(
    rules_path: &Path,
    rule_id: &str,
    project_slug: &str,
    source_file: &str,
    title: &str,
    body: &str,
) -> WpResult<()> {
    let existing = if rules_path.exists() {
        std::fs::read_to_string(rules_path)?
    } else {
        "# Global Rules (SSOT)\n\n<!-- Promoted and authored global rules appear below -->\n"
            .to_string()
    };

    let start_marker =
        format!("<!-- wp:rule id=\"{rule_id}\" source=\"{project_slug}/{source_file}\" -->");
    let end_marker = "<!-- /wp:rule -->";
    let block = format!("{start_marker}\n### {title}\n\n{body}\n{end_marker}");

    let updated = if let Some(start_idx) = existing.find(&format!("<!-- wp:rule id=\"{rule_id}\""))
    {
        let after_start = &existing[start_idx..];
        if let Some(rel_end) = after_start.find(end_marker) {
            let end_idx = start_idx + rel_end + end_marker.len();
            format!("{}{block}{}", &existing[..start_idx], &existing[end_idx..])
        } else {
            return Err(WpError::Integrity(format!(
                "corrupted wp:rule block for id '{rule_id}' in {}",
                rules_path.display()
            )));
        }
    } else {
        let mut s = existing;
        if !s.ends_with('\n') {
            s.push('\n');
        }
        s.push('\n');
        s.push_str(&block);
        s.push('\n');
        s
    };

    atomic_write(rules_path, &updated)
}

fn format_skill_markdown(
    skill_name: &str,
    title: &str,
    source_project: &str,
    body: &str,
) -> WpResult<String> {
    let single_line_title = sanitize_single_line(title);
    let quoted_desc = serde_json::to_string(&single_line_title)?;
    Ok(format!(
        "---\nname: {skill_name}\ndescription: {quoted_desc}\nsource_project: {source_project}\n---\n\n# {single_line_title}\n\n{body}\n"
    ))
}

fn derive_title(body: &str) -> String {
    for line in body.lines() {
        let cleaned = line
            .trim()
            .trim_start_matches('#')
            .trim_start_matches('-')
            .trim_start_matches('*')
            .trim();
        if !cleaned.is_empty() {
            let mut title: String = cleaned.chars().take(120).collect();
            title = title.trim().to_string();
            if !title.is_empty() {
                return title;
            }
        }
    }
    "Promoted Knowledge".to_string()
}
