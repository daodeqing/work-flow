use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::dto::common::ClientSource;
use crate::dto::sync::{CreatePromptPresetRequest, PromptPresetDto, UpdatePromptPresetRequest};
use crate::error::{WpError, WpResult};
use crate::sync::managed_block::validate_no_managed_markers;

pub const DEFAULT_PROMPT_CLIENTS: [ClientSource; 4] = [
    ClientSource::Antigravity,
    ClientSource::Codex,
    ClientSource::Claude,
    ClientSource::T3,
];

const MAX_NAME_CHARS: usize = 120;
const MAX_CATEGORY_CHARS: usize = 48;
const MAX_CONTENT_CHARS: usize = 20_000;

fn normalize_target_clients(raw: Option<Vec<ClientSource>>) -> Vec<ClientSource> {
    match raw {
        Some(list) => {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for c in list {
                if seen.insert(c) {
                    out.push(c);
                }
            }
            out
        }
        None => DEFAULT_PROMPT_CLIENTS.to_vec(),
    }
}

fn normalize_category(raw: Option<String>) -> WpResult<String> {
    let cat = raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("general")
        .to_string();
    if cat.chars().count() > MAX_CATEGORY_CHARS {
        return Err(WpError::Validation(format!(
            "prompt preset category must be 1..={MAX_CATEGORY_CHARS} chars"
        )));
    }
    validate_no_managed_markers(&cat, "prompt preset category")?;
    Ok(cat)
}

fn validate_name(raw: &str) -> WpResult<String> {
    let name = raw.trim().to_string();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(WpError::Validation(format!(
            "prompt preset name must be 1..={MAX_NAME_CHARS} chars"
        )));
    }
    validate_no_managed_markers(&name, "prompt preset name")?;
    Ok(name)
}

fn validate_content(raw: &str) -> WpResult<String> {
    let content = raw.trim().to_string();
    if content.is_empty() || content.chars().count() > MAX_CONTENT_CHARS {
        return Err(WpError::Validation(format!(
            "prompt preset content must be 1..={MAX_CONTENT_CHARS} chars"
        )));
    }
    validate_no_managed_markers(&content, "prompt preset content")?;
    Ok(content)
}

pub fn list_prompt_presets(conn: &Connection) -> WpResult<Vec<PromptPresetDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, category, content, enabled, target_clients_json, created_at, updated_at
         FROM prompt_presets
         ORDER BY updated_at DESC, created_at DESC, id DESC",
    )?;
    let rows = stmt.query_map([], row_to_prompt_preset_dto)?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item?);
    }
    Ok(out)
}

pub fn list_enabled_prompt_presets_ordered(conn: &Connection) -> WpResult<Vec<PromptPresetDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, category, content, enabled, target_clients_json, created_at, updated_at
         FROM prompt_presets
         WHERE enabled != 0
         ORDER BY created_at ASC, id ASC",
    )?;
    let rows = stmt.query_map([], row_to_prompt_preset_dto)?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item?);
    }
    Ok(out)
}

pub fn get_prompt_preset_by_id(conn: &Connection, id: &str) -> WpResult<PromptPresetDto> {
    conn.query_row(
        "SELECT id, name, category, content, enabled, target_clients_json, created_at, updated_at
         FROM prompt_presets WHERE id = ?1",
        [id],
        row_to_prompt_preset_dto,
    )
    .optional()?
    .ok_or_else(|| WpError::NotFound(format!("prompt preset '{id}' not found")))
}

pub fn create_prompt_preset(
    conn: &Connection,
    req: CreatePromptPresetRequest,
) -> WpResult<PromptPresetDto> {
    let name = validate_name(&req.name)?;
    let category = normalize_category(req.category)?;
    let content = validate_content(&req.content)?;
    let enabled = req.enabled.unwrap_or(true);
    let target_clients = normalize_target_clients(req.target_clients);
    let target_clients_json = serde_json::to_string(&target_clients)?;

    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<PromptPresetDto> {
        conn.execute(
            "INSERT INTO prompt_presets (
                id, name, category, content, enabled, target_clients_json, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![
                id,
                name,
                category,
                content,
                if enabled { 1 } else { 0 },
                target_clients_json,
                now,
            ],
        )?;
        get_prompt_preset_by_id(conn, &id)
    })();

    match res {
        Ok(dto) => {
            conn.execute_batch("COMMIT;")?;
            Ok(dto)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn update_prompt_preset(
    conn: &Connection,
    id: &str,
    req: UpdatePromptPresetRequest,
) -> WpResult<PromptPresetDto> {
    let current = get_prompt_preset_by_id(conn, id)?;
    let name = match req.name {
        Some(n) => validate_name(&n)?,
        None => current.name,
    };
    let category = match req.category {
        Some(c) => normalize_category(Some(c))?,
        None => current.category,
    };
    let content = match req.content {
        Some(c) => validate_content(&c)?,
        None => current.content,
    };
    let enabled = req.enabled.unwrap_or(current.enabled);
    let target_clients = match req.target_clients {
        Some(list) => normalize_target_clients(Some(list)),
        None => current.target_clients,
    };
    let target_clients_json = serde_json::to_string(&target_clients)?;
    let now = Utc::now().to_rfc3339();

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<PromptPresetDto> {
        conn.execute(
            "UPDATE prompt_presets
             SET name = ?1, category = ?2, content = ?3, enabled = ?4,
                 target_clients_json = ?5, updated_at = ?6
             WHERE id = ?7",
            params![
                name,
                category,
                content,
                if enabled { 1 } else { 0 },
                target_clients_json,
                now,
                id,
            ],
        )?;
        get_prompt_preset_by_id(conn, id)
    })();

    match res {
        Ok(dto) => {
            conn.execute_batch("COMMIT;")?;
            Ok(dto)
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    }
}

pub fn delete_prompt_preset(conn: &Connection, id: &str) -> WpResult<()> {
    let affected = conn.execute("DELETE FROM prompt_presets WHERE id = ?1", [id])?;
    if affected == 0 {
        return Err(WpError::NotFound(format!("prompt preset '{id}' not found")));
    }
    Ok(())
}

/// Composes the global managed block body for a specific client by combining
/// the base `global_rules.md` content with any enabled `prompt_presets` targeting that client.
/// Returns `base_rules` unchanged when no matching presets are enabled.
pub fn render_global_body_for_client(
    base_rules: &str,
    presets: &[PromptPresetDto],
    client: ClientSource,
) -> String {
    let matching: Vec<&PromptPresetDto> = presets
        .iter()
        .filter(|p| p.enabled && p.target_clients.contains(&client))
        .collect();
    if matching.is_empty() {
        return base_rules.to_string();
    }

    let mut out = String::new();
    let trimmed_base = base_rules.trim_end();
    if !trimmed_base.is_empty() {
        out.push_str(trimmed_base);
        out.push_str("\n\n");
    }
    out.push_str("## Personalized Prompts\n");
    for preset in matching {
        out.push('\n');
        out.push_str(&format!("### {} (`{}`)\n", preset.name, preset.category));
        out.push_str(preset.content.trim());
        out.push('\n');
    }
    out
}

fn row_to_prompt_preset_dto(row: &rusqlite::Row<'_>) -> rusqlite::Result<PromptPresetDto> {
    let enabled_int: i64 = row.get(4)?;
    let clients_json: String = row.get(5)?;
    let target_clients: Vec<ClientSource> =
        serde_json::from_str(&clients_json).unwrap_or_else(|_| DEFAULT_PROMPT_CLIENTS.to_vec());
    Ok(PromptPresetDto {
        id: row.get(0)?,
        name: row.get(1)?,
        category: row.get(2)?,
        content: row.get(3)?,
        enabled: enabled_int != 0,
        target_clients,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}
