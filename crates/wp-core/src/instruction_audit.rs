use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::Value;
use uuid::Uuid;

use crate::config::ResolvedClientRoots;
use crate::dto::common::ClientSource;
use crate::dto::intelligence::{
    ClientInstructionHealthDto, ClientMcpParityDto, ConfigSnapshotDiffDto,
    ConfigSnapshotDiffItemDto, ConfigSnapshotDto, CreateConfigSnapshotRequest,
    GuardrailTemplateDto, InstructionAuditOverviewDto, InstructionDriftRowDto,
    InstructionFindingDto,
};
use crate::dto::workbench::SkillWorkbenchListQuery;
use crate::error::{WpError, WpResult};
use crate::instructions::get_instructions_overview;
use crate::skill_workbench::{list_workbench_skills, PRIMARY_CLIENTS};
use crate::workspace::{atomic_write, strip_verbatim_prefix};

const ANTIGRAVITY_CAP_BYTES: usize = crate::sync::managed_block::ANTIGRAVITY_MAX_RULE_BYTES;

fn extract_rule_bullets(content: &str) -> Vec<String> {
    content
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("- ") || l.starts_with("* ") || l.starts_with("## "))
        .map(|l| {
            l.trim_start_matches(['-', '*', '#', ' '])
                .trim()
                .to_string()
        })
        .filter(|l| l.chars().count() >= 8)
        .collect()
}

pub(crate) fn contains_secret_like_token(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("begin rsa private")
        || lower.contains("begin openssh private")
        || lower.contains("begin private key")
        || text.contains("ghp_")
        || text.contains("gho_")
        || text.contains("github_pat_")
        || text.contains("AIza")
    {
        return true;
    }
    for (prefix, min_tail) in [("sk-", 18usize), ("AKIA", 14usize)] {
        if text.match_indices(prefix).any(|(pos, _)| {
            let prev_ok = text[..pos]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            prev_ok
                && text[pos + prefix.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .count()
                    >= min_tail
        }) {
            return true;
        }
    }
    false
}

fn inspect_client_mcp_servers(
    roots: &ResolvedClientRoots,
) -> BTreeMap<String, BTreeSet<ClientSource>> {
    let mut map: BTreeMap<String, BTreeSet<ClientSource>> = BTreeMap::new();

    if let Some(ref gemini_root) = roots.gemini_root {
        let p = gemini_root.join("config").join("mcp_config.json");
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = v.get("mcpServers").and_then(Value::as_object) {
                    for k in obj.keys() {
                        map.entry(k.clone())
                            .or_default()
                            .insert(ClientSource::Antigravity);
                    }
                }
            }
        }
    }

    if let Some(ref codex_home) = roots.codex_home {
        let p = codex_home.join("config.toml");
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(v) = toml::from_str::<toml::Value>(&raw) {
                if let Some(tbl) = v.get("mcp_servers").and_then(toml::Value::as_table) {
                    for k in tbl.keys() {
                        map.entry(k.clone())
                            .or_default()
                            .insert(ClientSource::Codex);
                    }
                }
            }
        }
    }

    if let Some(ref claude_json) = roots.claude_json_path {
        if let Ok(raw) = fs::read_to_string(claude_json) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = v.get("mcpServers").and_then(Value::as_object) {
                    for k in obj.keys() {
                        map.entry(k.clone())
                            .or_default()
                            .insert(ClientSource::Claude);
                    }
                }
            }
        }
    }

    map
}

/// Strictly READ-ONLY audit of all 4 client instruction files and MCP parity.
/// Never writes or touches any client configuration file.
pub fn audit_instructions(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> WpResult<InstructionAuditOverviewDto> {
    let overview = get_instructions_overview(conn, data_root, roots)?;
    let mut clients_health = Vec::with_capacity(overview.clients.len());
    let mut findings = Vec::new();
    let mut bullets_by_norm: BTreeMap<String, (String, BTreeSet<ClientSource>)> = BTreeMap::new();
    let mut active_clients: Vec<ClientSource> = Vec::new();

    for c in &overview.clients {
        let byte_count = c.raw_content.len();
        let estimated_tokens = (byte_count as u64).div_ceil(4);
        let bullets = extract_rule_bullets(&c.raw_content);
        let cap_bytes = if c.client == ClientSource::Antigravity {
            Some(ANTIGRAVITY_CAP_BYTES)
        } else {
            None
        };
        let cap_usage_pct = cap_bytes.map(|cap| {
            ((byte_count as f64 / cap as f64) * 100.0)
                .round()
                .clamp(0.0, 200.0) as u8
        });

        let mut warnings = Vec::new();
        let mut score = 100i32;

        if !c.exists {
            warnings.push("Instruction file does not exist yet".to_string());
            score -= 20;
        } else {
            active_clients.push(c.client);
            if byte_count > ANTIGRAVITY_CAP_BYTES && c.client == ClientSource::Antigravity {
                let msg = format!(
                    "Antigravity GEMINI.md ({byte_count} bytes) exceeds 24KB cap ({ANTIGRAVITY_CAP_BYTES} bytes)"
                );
                warnings.push(msg.clone());
                findings.push(InstructionFindingDto {
                    severity: "error".to_string(),
                    category: "cap".to_string(),
                    client: Some(c.client),
                    title: "Antigravity 24KB cap exceeded".to_string(),
                    detail: msg,
                });
                score -= 30;
            } else if byte_count > 18_000 {
                let msg = format!("Large instruction file ({byte_count} bytes); consider slimming");
                warnings.push(msg.clone());
                findings.push(InstructionFindingDto {
                    severity: "warn".to_string(),
                    category: "bloat".to_string(),
                    client: Some(c.client),
                    title: "Instruction file bloat".to_string(),
                    detail: msg,
                });
                score -= 10;
            }

            if contains_secret_like_token(&c.raw_content) {
                let msg =
                    "Possible credential or token literal detected in instruction file".to_string();
                warnings.push(msg.clone());
                findings.push(InstructionFindingDto {
                    severity: "error".to_string(),
                    category: "leak".to_string(),
                    client: Some(c.client),
                    title: "Potential secret in instructions".to_string(),
                    detail: msg,
                });
                score -= 30;
            }

            let lower = c.raw_content.to_ascii_lowercase();
            if lower.contains("always commit") && lower.contains("never commit") {
                findings.push(InstructionFindingDto {
                    severity: "warn".to_string(),
                    category: "conflict".to_string(),
                    client: Some(c.client),
                    title: "Conflicting commit directives".to_string(),
                    detail: "File contains both 'always commit' and 'never commit' phrasing."
                        .to_string(),
                });
                score -= 12;
            }

            for b in &bullets {
                let norm = b.to_ascii_lowercase();
                bullets_by_norm
                    .entry(norm)
                    .or_insert_with(|| (b.clone(), BTreeSet::new()))
                    .1
                    .insert(c.client);
            }
        }

        clients_health.push(ClientInstructionHealthDto {
            client: c.client,
            label: c.label.clone(),
            file_path: c.file_path.clone(),
            exists: c.exists,
            char_count: c.char_count,
            byte_count,
            line_count: c.line_count,
            estimated_tokens,
            rule_item_count: bullets.len(),
            cap_bytes,
            cap_usage_pct,
            updated_at: c.updated_at.clone(),
            score: score.clamp(0, 100) as u8,
            warnings,
        });
    }

    let mut drift_rows = Vec::new();
    if active_clients.len() >= 2 {
        for (_norm, (excerpt, present_set)) in bullets_by_norm {
            if present_set.len() >= active_clients.len() {
                continue;
            }
            let missing: Vec<ClientSource> = active_clients
                .iter()
                .copied()
                .filter(|c| !present_set.contains(c))
                .collect();
            if !missing.is_empty() {
                drift_rows.push(InstructionDriftRowDto {
                    rule_excerpt: excerpt.chars().take(120).collect(),
                    present_in: present_set.into_iter().collect(),
                    missing_in: missing,
                });
            }
        }
        drift_rows.truncate(20);
        if !drift_rows.is_empty() {
            findings.push(InstructionFindingDto {
                severity: "info".to_string(),
                category: "drift".to_string(),
                client: None,
                title: format!("{} rule(s) differ across active clients", drift_rows.len()),
                detail: "Some rules are present in one client file but absent in others."
                    .to_string(),
            });
        }
    }

    let mcp_targets = [
        ClientSource::Antigravity,
        ClientSource::Codex,
        ClientSource::Claude,
    ];
    let mcp_map = inspect_client_mcp_servers(roots);
    let mut mcp_parity = Vec::new();
    for (srv, present_set) in mcp_map {
        let missing: Vec<ClientSource> = mcp_targets
            .iter()
            .copied()
            .filter(|c| !present_set.contains(c))
            .collect();
        mcp_parity.push(ClientMcpParityDto {
            server_name: srv,
            present_in: present_set.into_iter().collect(),
            missing_in: missing,
        });
    }

    let sum_score: u32 = clients_health.iter().map(|c| u32::from(c.score)).sum();
    let overall_score = (sum_score / clients_health.len().max(1) as u32) as u8;

    Ok(InstructionAuditOverviewDto {
        generated_at: Utc::now().to_rfc3339(),
        overall_score,
        clients: clients_health,
        drift_rows,
        findings,
        mcp_parity,
    })
}

// ---------------------------------------------------------------------------
// Read-Only Config Snapshots (writes ONLY inside data_root/config_snapshots/)
// ---------------------------------------------------------------------------

pub fn create_config_snapshot(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: CreateConfigSnapshotRequest,
) -> WpResult<ConfigSnapshotDto> {
    let label = req.label.trim();
    if label.is_empty() {
        return Err(WpError::Validation(
            "snapshot label cannot be empty".to_string(),
        ));
    }
    let id = Uuid::new_v4().to_string();
    let snap_dir = data_root.join("config_snapshots").join(&id);
    fs::create_dir_all(&snap_dir)?;

    let overview = get_instructions_overview(conn, data_root, roots)?;
    let mut clients = Vec::new();
    for ci in &overview.clients {
        if ci.exists {
            clients.push(ci.client);
            let fname = format!("{}.md", ci.client.as_str());
            atomic_write(&snap_dir.join(fname), &ci.raw_content)?;
        }
    }
    let wb = list_workbench_skills(data_root, roots, SkillWorkbenchListQuery::default())?;
    let skills_count = wb.skills.len() as u32;
    let clients_json = serde_json::to_string(&clients)?;
    let snap_dir_str = strip_verbatim_prefix(&snap_dir);
    let now = Utc::now().to_rfc3339();
    let note = req.note.unwrap_or_default().trim().to_string();

    conn.execute(
        "INSERT INTO config_snapshots (id, label, note, snapshot_dir, clients_json, skills_count, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, label, note, snap_dir_str, clients_json, i64::from(skills_count), now],
    )?;

    Ok(ConfigSnapshotDto {
        id,
        label: label.to_string(),
        note,
        snapshot_dir: snap_dir_str,
        clients,
        skills_count,
        created_at: now,
    })
}

pub fn list_config_snapshots(conn: &Connection) -> WpResult<Vec<ConfigSnapshotDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, label, note, snapshot_dir, clients_json, skills_count, created_at
         FROM config_snapshots
         ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let clients_json: String = r.get(4)?;
        let skills_cnt: i64 = r.get(5)?;
        Ok(ConfigSnapshotDto {
            id: r.get(0)?,
            label: r.get(1)?,
            note: r.get(2)?,
            snapshot_dir: r.get(3)?,
            clients: serde_json::from_str(&clients_json).unwrap_or_default(),
            skills_count: skills_cnt.max(0) as u32,
            created_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn diff_config_snapshot(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    snapshot_id: &str,
) -> WpResult<ConfigSnapshotDiffDto> {
    let snap = list_config_snapshots(conn)?
        .into_iter()
        .find(|s| s.id == snapshot_id)
        .ok_or_else(|| WpError::NotFound(format!("config snapshot '{snapshot_id}' not found")))?;

    let overview = get_instructions_overview(conn, data_root, roots)?;
    let snap_dir = Path::new(&snap.snapshot_dir);
    let mut items = Vec::new();
    for cs in PRIMARY_CLIENTS {
        let file_name = format!("{}.md", cs.as_str());
        let snap_content = fs::read_to_string(snap_dir.join(&file_name)).unwrap_or_default();
        let cur_content = overview
            .clients
            .iter()
            .find(|c| c.client == cs)
            .map(|c| c.raw_content.clone())
            .unwrap_or_default();
        if snap_content.is_empty() && cur_content.is_empty() {
            continue;
        }
        items.push(ConfigSnapshotDiffItemDto {
            client: cs,
            file_name,
            changed: snap_content != cur_content,
            snapshot_content: snap_content,
            current_content: cur_content,
        });
    }

    Ok(ConfigSnapshotDiffDto {
        snapshot: snap,
        items,
    })
}

pub fn get_guardrail_template(client: &str) -> WpResult<GuardrailTemplateDto> {
    let clean = client.trim().to_ascii_lowercase();
    let (file_name, heading) = match clean.as_str() {
        "antigravity" => (
            "GEMINI.md",
            "Antigravity Orchestrator / Read-Only Reviewer Contract",
        ),
        "codex" => (
            "AGENTS.md",
            "Codex CLI Isolated Worktree & Ephemeral Review Contract",
        ),
        "claude" => (
            "CLAUDE.md",
            "Claude Code Worktree & Plan-Mode Read-Only Contract",
        ),
        "t3" => (
            "T3_INSTRUCTIONS.md",
            "T3 Non-MCP Web Client Self-Contained Slice Contract",
        ),
        other => {
            return Err(WpError::Validation(format!(
                "Unsupported client template '{other}'"
            )));
        }
    };
    let mcp_note = if clean == "t3" {
        "Paste the self-contained task contract from Work Flow Workflow Studio, and return structured findings with exact file paths and line numbers."
    } else {
        "Use Work Flow MCP tools (`workflow_list`, `workflow_get`, `workflow_get_for_project`, `get_project_context`, `handoff_update`, `project_record_verification`) directly instead of relying on long chat memory."
    };
    let markdown = format!(
        "## {heading}

- **Strictly Read-Only Review/Audit**: Reviewers MUST execute in fresh read-only sessions and NEVER modify source files or run Git mutations.
- **Controlled Git Boundary**: Only Work Flow desktop / explicit user commands perform merges, archive tags, and worktree cleanup.
- **Real Execution Evidence Required**: Never self-certify; record exact commands, exit codes, and commit SHAs.
- **Grounded Findings Only**: Cite exact `file_path:line_start`, severity, category, and actionable fix hint for every finding.
- **Multi-Client Sync**: {mcp_note}
"
    );
    Ok(GuardrailTemplateDto {
        client: clean,
        file_name: file_name.to_string(),
        markdown,
    })
}
