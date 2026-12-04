use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;
use wp_core::dto::analytics::{ClientActivityCount, GlobalAnalyticsDto, StatusCount};
use wp_core::dto::common::{ClientSource, IdeaStatus, ProjectStatus};
use wp_core::dto::relay::{
    MobileOverviewResponse, RelayIdeaDto, RelayNoteDto, RelayProjectSnapshot, RelaySyncRequest,
    RelaySyncResponse, RelayWorkflowBriefSnapshot, WebhookIdeaRequest, WebhookIdeaResponse,
};

use crate::error::RelayError;

const INIT_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS relay_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

INSERT OR IGNORE INTO relay_meta (key, value) VALUES ('last_seq', '0');

CREATE TABLE IF NOT EXISTS relay_ideas (
    id TEXT PRIMARY KEY,
    seq INTEGER UNIQUE,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    tags_json TEXT NOT NULL DEFAULT '[]',
    source_device TEXT,
    status TEXT NOT NULL DEFAULT 'inbox',
    origin TEXT NOT NULL CHECK(origin IN ('remote', 'hub')),
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_relay_ideas_origin_seq
    ON relay_ideas(origin, seq);

CREATE INDEX IF NOT EXISTS idx_relay_ideas_created
    ON relay_ideas(created_at DESC);

CREATE TABLE IF NOT EXISTS remote_notes (
    id TEXT PRIMARY KEY,
    seq INTEGER NOT NULL UNIQUE,
    project_slug TEXT NOT NULL,
    content TEXT NOT NULL,
    source_device TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_remote_notes_seq
    ON remote_notes(seq);

CREATE TABLE IF NOT EXISTS snapshot_projects (
    id TEXT PRIMARY KEY,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    status TEXT NOT NULL,
    next_action TEXT,
    stalled INTEGER NOT NULL DEFAULT 0,
    stale_days INTEGER NOT NULL DEFAULT 0,
    latest_handoff_summary TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshot_state (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    global_metrics_json TEXT NOT NULL,
    workflow_brief_json TEXT,
    updated_at TEXT NOT NULL
);
"#;

#[derive(Clone)]
pub struct RelayDb {
    conn: Arc<Mutex<Connection>>,
}

impl RelayDb {
    pub fn open(db_path: &Path) -> Result<Self, RelayError> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    RelayError::internal(format!(
                        "failed to create relay db directory '{}': {err}",
                        parent.display()
                    ))
                })?;
            }
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "
            PRAGMA busy_timeout = 5000;
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;
            ",
        )?;
        conn.execute_batch(INIT_SQL)?;
        let has_brief_col: bool = {
            let mut stmt = conn.prepare("PRAGMA table_info(snapshot_state)")?;
            let cols: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .filter_map(Result::ok)
                .collect();
            cols.iter().any(|c| c == "workflow_brief_json")
        };
        if !has_brief_col {
            conn.execute_batch("ALTER TABLE snapshot_state ADD COLUMN workflow_brief_json TEXT;")?;
        }
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn insert_webhook_idea(
        &self,
        req: WebhookIdeaRequest,
    ) -> Result<WebhookIdeaResponse, RelayError> {
        let title = req.title.trim().to_string();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(RelayError::validation(
                "idea title must be 1..=200 non-whitespace characters",
            ));
        }
        let body = req
            .body
            .map(|b| b.trim_end().to_string())
            .unwrap_or_default();
        let tags: Vec<String> = req
            .tags
            .into_iter()
            .map(|t| t.trim().trim_start_matches('#').trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let tags_json = serde_json::to_string(&tags)?;
        let source_device = req
            .source_device
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let id = Uuid::new_v4().to_string();
        let created_at = Utc::now().to_rfc3339();

        let conn = self
            .conn
            .lock()
            .map_err(|_| RelayError::internal("database mutex poisoned"))?;

        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<WebhookIdeaResponse, RelayError> {
            let seq = allocate_next_seq(&conn)?;
            conn.execute(
                "INSERT INTO relay_ideas (id, seq, title, body, tags_json, source_device, status, origin, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'inbox', 'remote', ?7)",
                params![id, seq, title, body, tags_json, source_device, created_at],
            )?;
            Ok(WebhookIdeaResponse {
                id,
                seq,
                created_at,
            })
        })();

        match res {
            Ok(out) => {
                conn.execute_batch("COMMIT;")?;
                Ok(out)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(err)
            }
        }
    }

    pub fn insert_mobile_note(
        &self,
        project_slug: &str,
        content: &str,
        source_device: Option<String>,
    ) -> Result<RelayNoteDto, RelayError> {
        let slug = project_slug.trim().to_string();
        if slug.is_empty() {
            return Err(RelayError::validation("project_slug cannot be empty"));
        }
        let content_clean = content.trim().to_string();
        if content_clean.is_empty() {
            return Err(RelayError::validation("content cannot be empty"));
        }
        let source_device = source_device
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let id = Uuid::new_v4().to_string();
        let created_at = Utc::now().to_rfc3339();

        let conn = self
            .conn
            .lock()
            .map_err(|_| RelayError::internal("database mutex poisoned"))?;

        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<RelayNoteDto, RelayError> {
            let seq = allocate_next_seq(&conn)?;
            conn.execute(
                "INSERT INTO remote_notes (id, seq, project_slug, content, source_device, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, seq, slug, content_clean, source_device, created_at],
            )?;
            Ok(RelayNoteDto {
                id,
                seq,
                project_slug: slug,
                content: content_clean,
                source_device,
                created_at,
            })
        })();

        match res {
            Ok(out) => {
                conn.execute_batch("COMMIT;")?;
                Ok(out)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(err)
            }
        }
    }

    pub fn process_sync(&self, req: RelaySyncRequest) -> Result<RelaySyncResponse, RelayError> {
        let since = req.since_seq.max(0);
        let now = Utc::now().to_rfc3339();
        let metrics_json = serde_json::to_string(&req.global_metrics)?;

        let conn = self
            .conn
            .lock()
            .map_err(|_| RelayError::internal("database mutex poisoned"))?;

        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<RelaySyncResponse, RelayError> {
            for idea in req.local_ideas {
                let title = idea.title.trim();
                if idea.id.trim().is_empty() || title.is_empty() {
                    continue;
                }
                let tags_json = serde_json::to_string(&idea.tags)?;
                conn.execute(
                    "INSERT INTO relay_ideas (id, seq, title, body, tags_json, source_device, status, origin, created_at)
                     VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, 'hub', ?7)
                     ON CONFLICT(id) DO UPDATE SET
                         title = excluded.title,
                         body = excluded.body,
                         tags_json = excluded.tags_json,
                         status = excluded.status
                     WHERE relay_ideas.origin = 'hub'",
                    params![
                        idea.id,
                        title,
                        idea.body,
                        tags_json,
                        idea.source_device,
                        idea.status.as_str(),
                        idea.created_at,
                    ],
                )?;
            }

            conn.execute("DELETE FROM snapshot_projects", [])?;
            for proj in req.projects_snapshot {
                conn.execute(
                    "INSERT INTO snapshot_projects (
                        id, slug, name, status, next_action, stalled, stale_days,
                        latest_handoff_summary, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        proj.id,
                        proj.slug,
                        proj.name,
                        proj.status.as_str(),
                        proj.next_action,
                        if proj.stalled { 1 } else { 0 },
                        proj.stale_days,
                        proj.latest_handoff_summary,
                        proj.updated_at,
                    ],
                )?;
            }

            let brief_json = req
                .workflow_brief
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            conn.execute(
                "INSERT INTO snapshot_state (id, global_metrics_json, workflow_brief_json, updated_at)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET
                     global_metrics_json = excluded.global_metrics_json,
                     workflow_brief_json = COALESCE(excluded.workflow_brief_json, snapshot_state.workflow_brief_json),
                     updated_at = excluded.updated_at",
                params![metrics_json, brief_json, now],
            )?;

            let mut remote_ideas = Vec::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT id, seq, title, body, tags_json, source_device, status, created_at
                     FROM relay_ideas
                     WHERE origin = 'remote' AND seq > ?1
                     ORDER BY seq ASC",
                )?;
                let rows = stmt.query_map([since], row_to_relay_idea)?;
                for row in rows {
                    remote_ideas.push(row?);
                }
            }

            let mut remote_notes = Vec::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT id, seq, project_slug, content, source_device, created_at
                     FROM remote_notes
                     WHERE seq > ?1
                     ORDER BY seq ASC",
                )?;
                let rows = stmt.query_map([since], |row| {
                    Ok(RelayNoteDto {
                        id: row.get(0)?,
                        seq: row.get(1)?,
                        project_slug: row.get(2)?,
                        content: row.get(3)?,
                        source_device: row.get(4)?,
                        created_at: row.get(5)?,
                    })
                })?;
                for row in rows {
                    remote_notes.push(row?);
                }
            }

            let latest_seq = current_last_seq(&conn)?;
            Ok(RelaySyncResponse {
                latest_seq,
                remote_ideas,
                remote_notes,
            })
        })();

        match res {
            Ok(out) => {
                conn.execute_batch("COMMIT;")?;
                Ok(out)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(err)
            }
        }
    }

    pub fn get_mobile_overview(&self) -> Result<MobileOverviewResponse, RelayError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| RelayError::internal("database mutex poisoned"))?;

        let mut projects = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, slug, name, status, next_action, stalled, stale_days,
                        latest_handoff_summary, updated_at
                 FROM snapshot_projects
                 ORDER BY updated_at DESC, name ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                let status_str: String = row.get(3)?;
                let status =
                    ProjectStatus::from_db_str(&status_str).unwrap_or(ProjectStatus::Incubating);
                let stalled_int: i64 = row.get(5)?;
                Ok(RelayProjectSnapshot {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    name: row.get(2)?,
                    status,
                    next_action: row.get(4)?,
                    stalled: stalled_int != 0,
                    stale_days: row.get(6)?,
                    latest_handoff_summary: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })?;
            for row in rows {
                projects.push(row?);
            }
        }

        let state_row: Option<(String, Option<String>)> = conn
            .query_row(
                "SELECT global_metrics_json, workflow_brief_json FROM snapshot_state WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (global_metrics, workflow_brief) = match state_row {
            Some((metrics_raw, brief_raw)) => (
                serde_json::from_str(&metrics_raw).unwrap_or_else(|_| empty_global_metrics()),
                brief_raw.and_then(|b| serde_json::from_str::<RelayWorkflowBriefSnapshot>(&b).ok()),
            ),
            None => (empty_global_metrics(), None),
        };

        let mut recent_ideas = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, seq, title, body, tags_json, source_device, status, created_at
                 FROM relay_ideas
                 ORDER BY created_at DESC, COALESCE(seq, 0) DESC, rowid DESC
                 LIMIT 30",
            )?;
            let rows = stmt.query_map([], row_to_relay_idea)?;
            for row in rows {
                recent_ideas.push(row?);
            }
        }

        Ok(MobileOverviewResponse {
            projects,
            global_metrics,
            recent_ideas,
            workflow_brief,
        })
    }
}

fn current_last_seq(conn: &Connection) -> Result<i64, RelayError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM relay_meta WHERE key = 'last_seq'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0)
        .max(0))
}

fn allocate_next_seq(conn: &Connection) -> Result<i64, RelayError> {
    let next = current_last_seq(conn)? + 1;
    conn.execute(
        "INSERT INTO relay_meta (key, value) VALUES ('last_seq', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [next.to_string()],
    )?;
    Ok(next)
}

fn row_to_relay_idea(row: &rusqlite::Row<'_>) -> rusqlite::Result<RelayIdeaDto> {
    let tags_json: String = row.get(4)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let status_str: String = row.get(6)?;
    let status = IdeaStatus::from_db_str(&status_str).unwrap_or(IdeaStatus::Inbox);
    let seq: Option<i64> = row.get(1)?;
    Ok(RelayIdeaDto {
        id: row.get(0)?,
        seq: seq.unwrap_or(0),
        title: row.get(2)?,
        body: row.get(3)?,
        tags,
        source_device: row.get(5)?,
        status,
        created_at: row.get(7)?,
    })
}

pub fn empty_global_metrics() -> GlobalAnalyticsDto {
    GlobalAnalyticsDto {
        window_days: 30,
        total_projects: 0,
        stalled_projects: 0,
        total_ideas: 0,
        inbox_ideas: 0,
        total_handoffs: 0,
        projects_by_status: ProjectStatus::ALL
            .iter()
            .map(|&status| StatusCount { status, count: 0 })
            .collect(),
        activity_over_time: Vec::new(),
        client_activity: ClientSource::ALL
            .iter()
            .map(|&client_source| ClientActivityCount {
                client_source,
                handoffs: 0,
                sessions: 0,
                total: 0,
            })
            .collect(),
    }
}
