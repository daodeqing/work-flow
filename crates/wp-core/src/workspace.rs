use std::io::Write;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::dto::common::ProjectStatus;
use crate::error::{WpError, WpResult};

pub fn is_windows_reserved_device_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

pub fn validate_slug(slug: &str) -> WpResult<()> {
    if slug.is_empty() || slug.len() > 64 {
        return Err(WpError::PathSafety(format!(
            "invalid project slug '{slug}': must be 1..=64 chars"
        )));
    }
    if slug.contains("..")
        || slug.contains('/')
        || slug.contains('\\')
        || slug.contains('\0')
        || slug.chars().any(|c| c.is_whitespace())
    {
        return Err(WpError::PathSafety(format!(
            "invalid project slug '{slug}': forbidden path characters"
        )));
    }
    if is_windows_reserved_device_name(slug) {
        return Err(WpError::Validation(format!(
            "invalid slug '{slug}': Windows reserved device name"
        )));
    }
    let bytes = slug.as_bytes();
    let is_alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !is_alnum(bytes[0]) || !is_alnum(bytes[bytes.len() - 1]) {
        return Err(WpError::PathSafety(format!(
            "invalid project slug '{slug}': must start and end with [a-z0-9]"
        )));
    }
    if !bytes.iter().all(|&b| is_alnum(b) || b == b'-') {
        return Err(WpError::PathSafety(format!(
            "invalid project slug '{slug}': allowed characters are [a-z0-9-]"
        )));
    }
    Ok(())
}

pub fn slugify(name: &str, fallback_suffix: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 64 {
        out.truncate(64);
        while out.ends_with('-') {
            out.pop();
        }
    }
    if out.is_empty() {
        let clean_suffix: String = fallback_suffix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .take(12)
            .collect();
        let suffix = if clean_suffix.is_empty() {
            "item".to_string()
        } else {
            clean_suffix
        };
        format!("project-{suffix}")
    } else {
        out
    }
}

pub fn strip_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy().into_owned();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

pub(crate) fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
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

pub(crate) struct SyncFileLock(#[allow(dead_code)] std::fs::File);

pub(crate) fn acquire_sync_file_lock(data_root: &Path) -> WpResult<SyncFileLock> {
    std::fs::create_dir_all(data_root)?;
    let lock_path = data_root.join("sync.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    file.lock()?;
    Ok(SyncFileLock(file))
}

pub fn atomic_write(path: &Path, content: &str) -> WpResult<()> {
    atomic_write_bytes(path, content.as_bytes())
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> WpResult<()> {
    let parent = path.parent().ok_or_else(|| {
        WpError::PathSafety(format!("path '{}' has no parent directory", path.display()))
    })?;
    if let Ok(smeta) = std::fs::symlink_metadata(path) {
        if smeta.is_dir() || is_reparse_or_symlink(&smeta) {
            return Err(WpError::PathSafety(format!(
                "refusing to overwrite directory, symlink, or reparse point '{}'",
                path.display()
            )));
        }
    }
    std::fs::create_dir_all(parent)?;

    let tmp_name = format!(".wp-tmp-{}", Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(WpError::Io(err.to_string()));
    }

    for attempt in 0..5 {
        match std::fs::rename(&tmp_path, path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && attempt < 4 => {
                std::thread::sleep(std::time::Duration::from_millis(5 * (attempt + 1) as u64));
            }
            Err(err) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(WpError::Io(err.to_string()));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp_path);
    Ok(())
}

pub fn init_data_root(data_root: &Path) -> WpResult<()> {
    std::fs::create_dir_all(data_root)?;
    std::fs::create_dir_all(data_root.join("projects"))?;
    std::fs::create_dir_all(data_root.join("ssot"))?;
    std::fs::create_dir_all(data_root.join("ssot").join("skills"))?;
    std::fs::create_dir_all(data_root.join("backups"))?;
    std::fs::create_dir_all(data_root.join("tmp"))?;

    let global_rules = data_root.join("ssot").join("global_rules.md");
    if !global_rules.exists() {
        atomic_write(
            &global_rules,
            "# Global Rules (SSOT)\n\n<!-- Promoted and authored global rules appear below -->\n",
        )?;
    }
    Ok(())
}

pub fn project_dir(data_root: &Path, slug: &str) -> WpResult<PathBuf> {
    validate_slug(slug)?;
    Ok(data_root.join("projects").join(slug))
}

pub fn init_project_dir(
    data_root: &Path,
    slug: &str,
    project_name: &str,
    status: ProjectStatus,
    next_action: Option<&str>,
    now_iso: &str,
    seed_context: Option<&str>,
) -> WpResult<PathBuf> {
    let dir = project_dir(data_root, slug)?;
    std::fs::create_dir_all(dir.join("archive"))?;

    let status_path = dir.join("STATUS.md");
    if !status_path.exists() {
        let next_line = next_action.unwrap_or("(none)");
        let mut status_md = format!(
            "# Status: {project_name}\n\n- **Slug**: `{slug}`\n- **Status**: `{}`\n- **Next Action**: {next_line}\n- **Updated**: `{now_iso}`\n",
            status.as_str()
        );
        if let Some(seed) = seed_context {
            let trimmed = seed.trim();
            if !trimmed.is_empty() {
                status_md.push_str("\n## Seed Context\n\n");
                status_md.push_str(trimmed);
                status_md.push('\n');
            }
        }
        status_md.push_str("\n## Recent Handoffs\n");
        atomic_write(&status_path, &status_md)?;
    }

    let decisions_path = dir.join("DECISIONS.md");
    if !decisions_path.exists() {
        atomic_write(
            &decisions_path,
            &format!("# Decisions: {project_name}\n\n## Entries\n"),
        )?;
    }

    let memory_path = dir.join("MEMORY.md");
    if !memory_path.exists() {
        atomic_write(
            &memory_path,
            &format!("# Memory: {project_name}\n\n## Entries\n"),
        )?;
    }

    let changelog_path = dir.join("CHANGELOG.md");
    if !changelog_path.exists() {
        atomic_write(&changelog_path, &format!("# Changelog: {project_name}\n"))?;
    }

    Ok(dir)
}

pub fn update_status_md(
    data_root: &Path,
    slug: &str,
    project_name: &str,
    status: ProjectStatus,
    next_action: Option<&str>,
    updated_at: &str,
    new_handoff: Option<(&str, &str, &[String], Option<&str>)>,
) -> WpResult<()> {
    let dir = project_dir(data_root, slug)?;
    let status_path = dir.join("STATUS.md");
    let existing = if status_path.exists() {
        std::fs::read_to_string(&status_path)?
    } else {
        init_project_dir(
            data_root,
            slug,
            project_name,
            status,
            next_action,
            updated_at,
            None,
        )?;
        std::fs::read_to_string(&status_path)?
    };

    let (_, tail_opt) = existing
        .split_once("## Recent Handoffs")
        .map(|(head, tail)| (head, Some(tail)))
        .unwrap_or((&existing, None));

    let seed_section = existing
        .split_once("## Seed Context")
        .and_then(|(_, rest)| rest.split_once("## Recent Handoffs").map(|(s, _)| s))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("\n## Seed Context\n\n{s}\n"))
        .unwrap_or_default();

    let next_line = next_action
        .map(crate::handoffs::sanitize_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "(none)".to_string());
    let clean_name = crate::handoffs::sanitize_single_line(project_name);
    let mut out = format!(
        "# Status: {clean_name}\n\n- **Slug**: `{slug}`\n- **Status**: `{}`\n- **Next Action**: {next_line}\n- **Updated**: `{updated_at}`\n{seed_section}\n## Recent Handoffs\n",
        status.as_str()
    );

    if let Some((ts, client, lines, decision)) = new_handoff {
        out.push_str(&format!("\n### [{ts}] {client}\n"));
        for line in lines {
            let clean = crate::handoffs::sanitize_single_line(line);
            if !clean.is_empty() {
                out.push_str(&format!("- {clean}\n"));
            }
        }
        if let Some(dec) = decision {
            let trimmed = crate::handoffs::sanitize_single_line(dec);
            if !trimmed.is_empty() {
                out.push_str(&format!("- Decision: {trimmed}\n"));
            }
        }
    }

    if let Some(tail) = tail_opt {
        let trimmed_tail = tail.trim_start_matches('\n').trim_end();
        if !trimmed_tail.is_empty() {
            out.push('\n');
            out.push_str(trimmed_tail);
            out.push('\n');
        }
    }

    atomic_write(&status_path, &out)
}

pub fn append_decision_entry(
    data_root: &Path,
    slug: &str,
    project_name: &str,
    ts: &str,
    client: &str,
    decision: &str,
) -> WpResult<()> {
    let dir = project_dir(data_root, slug)?;
    let decisions_path = dir.join("DECISIONS.md");
    let mut content = if decisions_path.exists() {
        std::fs::read_to_string(&decisions_path)?
    } else {
        format!("# Decisions: {project_name}\n\n## Entries\n")
    };
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&format!(
        "\n### [{ts}] {client} Decision\n{}\n",
        decision.trim()
    ));
    atomic_write(&decisions_path, &content)
}
