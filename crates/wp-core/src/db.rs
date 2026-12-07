use std::path::Path;

use chrono::Utc;
use rusqlite::Connection;

use crate::error::WpResult;

const MIGRATION_0001_SQL: &str = include_str!("../migrations/0001_init.sql");
const MIGRATION_0002_SQL: &str = include_str!("../migrations/0002_m2.sql");
const MIGRATION_0003_SQL: &str = include_str!("../migrations/0003_m5.sql");
const MIGRATION_0004_SQL: &str = include_str!("../migrations/0004_project_discovery.sql");
const MIGRATION_0005_SQL: &str = include_str!("../migrations/0005_discovery_client_counts.sql");
const MIGRATION_0006_SQL: &str = include_str!("../migrations/0006_idea_project_and_prompts.sql");
const MIGRATION_0007_SQL: &str = include_str!("../migrations/0007_daily_client_sessions.sql");
const MIGRATION_0008_SQL: &str = include_str!("../migrations/0008_sessions_parser_version.sql");
const MIGRATION_0009_SQL: &str = include_str!("../migrations/0009_project_milestones.sql");
const MIGRATION_0010_SQL: &str = include_str!("../migrations/0010_github_integration.sql");
const MIGRATION_0011_SQL: &str = include_str!("../migrations/0011_workflow_intelligence.sql");
const MIGRATION_0012_SQL: &str = include_str!("../migrations/0012_sessions_perf_indexes.sql");
const MIGRATION_0013_SQL: &str = include_str!("../migrations/0013_pipeline_orchestration.sql");
const MIGRATION_0014_SQL: &str = include_str!("../migrations/0014_workflows.sql");
const MIGRATION_0015_SQL: &str = include_str!("../migrations/0015_workflow_sync_batches.sql");
const MIGRATION_0016_SQL: &str =
    include_str!("../migrations/0016_commit_verifications_and_handoff_context.sql");
const MIGRATION_0017_SQL: &str =
    include_str!("../migrations/0017_clear_unmodified_builtin_workflow.sql");
const MIGRATION_0018_SQL: &str = include_str!("../migrations/0018_skill_routing_policies.sql");
const MIGRATION_0019_SQL: &str =
    include_str!("../migrations/0019_custom_clients_and_decisions_usage.sql");

pub fn open_connection(db_path: &Path) -> WpResult<Connection> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)?;
    configure_pragmas(&conn)?;
    run_migrations(&conn)?;
    Ok(conn)
}

pub(crate) fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

pub(crate) fn execute_batch_with_retry(conn: &Connection, sql: &str) -> WpResult<()> {
    for attempt in 0..25 {
        match conn.execute_batch(sql) {
            Ok(()) => return Ok(()),
            Err(err) if is_sqlite_busy(&err) && attempt < 24 => {
                let backoff_ms = 5 + ((attempt as u64) * 5).min(50);
                std::thread::sleep(std::time::Duration::from_millis(backoff_ms));
            }
            Err(err) => return Err(err.into()),
        }
    }
    unreachable!()
}

pub fn configure_pragmas(conn: &Connection) -> WpResult<()> {
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    execute_batch_with_retry(conn, "PRAGMA journal_mode = WAL;")?;
    conn.execute_batch(
        "
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA cache_size = -8192;
        PRAGMA mmap_size = 0;
        PRAGMA temp_store = FILE;
        PRAGMA wal_autocheckpoint = 1000;
        ",
    )?;
    Ok(())
}

pub fn run_migrations(conn: &Connection) -> WpResult<()> {
    // Disable foreign_keys before BEGIN IMMEDIATE if migration 0019 needs to
    // rebuild `sessions` without firing ON DELETE CASCADE on child tables.
    let needs_fk_off = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        == 0
        || conn
            .query_row(
                "SELECT COUNT(*) FROM schema_migrations WHERE version = 19",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            == 0;
    if needs_fk_off {
        let _ = conn.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA legacy_alter_table = ON;");
    }

    execute_batch_with_retry(conn, "BEGIN IMMEDIATE;")?;
    let res = (|| -> WpResult<()> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at TEXT NOT NULL
            );
            ",
        )?;
        let applied: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 1",
            [],
            |row| row.get(0),
        )?;
        if applied == 0 {
            conn.execute_batch(MIGRATION_0001_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (1, '0001_init', ?1)",
                [now],
            )?;
        }
        let applied_m2: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 2",
            [],
            |row| row.get(0),
        )?;
        if applied_m2 == 0 {
            conn.execute_batch(MIGRATION_0002_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (2, '0002_m2', ?1)",
                [now],
            )?;
        }
        let applied_m5: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 3",
            [],
            |row| row.get(0),
        )?;
        if applied_m5 == 0 {
            conn.execute_batch(MIGRATION_0003_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (3, '0003_m5', ?1)",
                [now],
            )?;
        }
        let applied_m6: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 4",
            [],
            |row| row.get(0),
        )?;
        if applied_m6 == 0 {
            conn.execute_batch(MIGRATION_0004_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (4, '0004_project_discovery', ?1)",
                [now],
            )?;
        }
        let applied_m7: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 5",
            [],
            |row| row.get(0),
        )?;
        if applied_m7 == 0 {
            conn.execute_batch(MIGRATION_0005_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (5, '0005_discovery_client_counts', ?1)",
                [now],
            )?;
        }
        let applied_m8: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 6",
            [],
            |row| row.get(0),
        )?;
        if applied_m8 == 0 {
            conn.execute_batch(MIGRATION_0006_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (6, '0006_idea_project_and_prompts', ?1)",
                [now],
            )?;
        }
        let applied_m9: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 7",
            [],
            |row| row.get(0),
        )?;
        if applied_m9 == 0 {
            conn.execute_batch(MIGRATION_0007_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (7, '0007_daily_client_sessions', ?1)",
                [now],
            )?;
        }
        let applied_m10: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 8",
            [],
            |row| row.get(0),
        )?;
        if applied_m10 == 0 {
            conn.execute_batch(MIGRATION_0008_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (8, '0008_sessions_parser_version', ?1)",
                [now],
            )?;
        }
        let applied_m11: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 9",
            [],
            |row| row.get(0),
        )?;
        if applied_m11 == 0 {
            conn.execute_batch(MIGRATION_0009_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (9, '0009_project_milestones', ?1)",
                [now],
            )?;
        }
        let applied_m12: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 10",
            [],
            |row| row.get(0),
        )?;
        if applied_m12 == 0 {
            conn.execute_batch(MIGRATION_0010_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (10, '0010_github_integration', ?1)",
                [now],
            )?;
        }
        let applied_m13: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 11",
            [],
            |row| row.get(0),
        )?;
        if applied_m13 == 0 {
            conn.execute_batch(MIGRATION_0011_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (11, '0011_workflow_intelligence', ?1)",
                [now],
            )?;
        }
        let applied_m14: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 12",
            [],
            |row| row.get(0),
        )?;
        if applied_m14 == 0 {
            conn.execute_batch(MIGRATION_0012_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (12, '0012_sessions_perf_indexes', ?1)",
                [now],
            )?;
        }
        let applied_m15: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 13",
            [],
            |row| row.get(0),
        )?;
        if applied_m15 == 0 {
            conn.execute_batch(MIGRATION_0013_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (13, '0013_pipeline_orchestration', ?1)",
                [now],
            )?;
        }
        let applied_m16: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 14",
            [],
            |row| row.get(0),
        )?;
        if applied_m16 == 0 {
            conn.execute_batch(MIGRATION_0014_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (14, '0014_workflows', ?1)",
                [now],
            )?;
        }
        let applied_m17: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 15",
            [],
            |row| row.get(0),
        )?;
        if applied_m17 == 0 {
            conn.execute_batch(MIGRATION_0015_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (15, '0015_workflow_sync_batches', ?1)",
                [now],
            )?;
        }
        let applied_m18: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 16",
            [],
            |row| row.get(0),
        )?;
        if applied_m18 == 0 {
            conn.execute_batch(MIGRATION_0016_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (16, '0016_commit_verifications_and_handoff_context', ?1)",
                [now],
            )?;
        }
        let applied_m19: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 17",
            [],
            |row| row.get(0),
        )?;
        if applied_m19 == 0 {
            conn.execute_batch(MIGRATION_0017_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (17, '0017_clear_unmodified_builtin_workflow', ?1)",
                [now],
            )?;
        }
        let applied_m20: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 18",
            [],
            |row| row.get(0),
        )?;
        if applied_m20 == 0 {
            conn.execute_batch(MIGRATION_0018_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (18, '0018_skill_routing_policies', ?1)",
                [now],
            )?;
        }
        let applied_m21: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = 19",
            [],
            |row| row.get(0),
        )?;
        if applied_m21 == 0 {
            conn.execute_batch(MIGRATION_0019_SQL)?;
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO schema_migrations(version, name, applied_at) VALUES (19, '0019_custom_clients_and_decisions_usage', ?1)",
                [now],
            )?;
        }
        Ok(())
    })();

    let outcome = match res {
        Ok(()) => conn.execute_batch("COMMIT;").map_err(Into::into),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    };
    if needs_fk_off {
        let _ = conn.execute_batch("PRAGMA legacy_alter_table = OFF; PRAGMA foreign_keys = ON;");
    }
    outcome
}

/// Escapes `%`, `_`, and `\` for SQLite `LIKE ... ESCAPE '\'`.
pub fn escape_like_pattern(term: &str) -> String {
    let mut out = String::with_capacity(term.len());
    for ch in term.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

pub enum SearchQueryMode {
    Empty,
    Fts(String),
    Like(Vec<String>),
}

pub const MAX_SEARCH_TERMS: usize = 32;

/// Builds a safe query plan for bilingual (CJK + ASCII) search on `trigram` FTS5 tables.
/// Uses FTS5 trigram `MATCH` when every whitespace-delimited term has >= 3 chars and contains
/// no risky FTS5 punctuation edge cases; otherwise falls back to parameterized `LIKE` patterns.
/// Deduplicates terms and bounds term count to avoid SQLite expression tree depth overflow.
pub fn build_bilingual_search_plan(raw_query: &str) -> SearchQueryMode {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return SearchQueryMode::Empty;
    }

    let mut seen = std::collections::HashSet::new();
    let mut terms: Vec<&str> = Vec::new();
    for t in trimmed.split_whitespace() {
        if seen.insert(t) {
            terms.push(t);
            if terms.len() >= MAX_SEARCH_TERMS {
                break;
            }
        }
    }
    if terms.is_empty() {
        return SearchQueryMode::Empty;
    }

    let can_use_fts = terms.iter().all(|term| {
        term.chars().count() >= 3
            && term
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || is_cjk(c))
    });

    if can_use_fts {
        let fts_expr = terms
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" ");
        SearchQueryMode::Fts(fts_expr)
    } else {
        let patterns = terms
            .iter()
            .map(|t| format!("%{}%", escape_like_pattern(t)))
            .collect();
        SearchQueryMode::Like(patterns)
    }
}

pub fn is_cjk(ch: char) -> bool {
    let cp = ch as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x3000..=0x303F).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
        || (0x20000..=0x2A6DF).contains(&cp)
}

#[cfg(test)]
mod tests {
    use super::open_connection;
    use tempfile::TempDir;

    #[test]
    fn open_connection_sets_bounded_pragmas_and_covering_indexes() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();

        let cache_size: i64 = conn
            .query_row("PRAGMA cache_size;", [], |r| r.get(0))
            .unwrap();
        let mmap_size: i64 = conn
            .query_row("PRAGMA mmap_size;", [], |r| r.get(0))
            .unwrap();
        let temp_store: i64 = conn
            .query_row("PRAGMA temp_store;", [], |r| r.get(0))
            .unwrap();
        let wal_auto: i64 = conn
            .query_row("PRAGMA wal_autocheckpoint;", [], |r| r.get(0))
            .unwrap();

        assert_eq!(cache_size, -8192);
        assert_eq!(mmap_size, 0);
        assert_eq!(temp_store, 1); // FILE
        assert_eq!(wal_auto, 1000);

        let explain_meta: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT source_path, external_session_id, source_mtime, source_size, source_sha256,
                        title, preview, parser_version, session_updated_at, message_count
                 FROM sessions",
                [],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            explain_meta.contains("COVERING INDEX idx_sessions_index_meta"),
            "expected covering index for existing sessions map, got: {explain_meta}"
        );

        let explain_ws: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT client, workspace_path, session_updated_at, source_mtime, source_path
                 FROM sessions",
                [],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            explain_ws.contains("COVERING INDEX idx_sessions_workspace_stats"),
            "expected covering index for workspace stats, got: {explain_ws}"
        );

        let explain_ver: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT 1 FROM sessions WHERE parser_version < 4",
                [],
                |r| r.get::<_, String>(3),
            )
            .unwrap();
        assert!(
            explain_ver.contains("idx_sessions_parser_version"),
            "expected parser_version index, got: {explain_ver}"
        );
    }

    #[test]
    fn migration_0017_removes_untouched_builtin_and_preserves_modified_or_bound_workflow() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM workflows", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "fresh DB should start with 0 workflows");

        // Insert a user-modified builtin workflow -> re-running migration 0017 keeps it
        conn.execute(
            "INSERT INTO workflows (
                id, name, description, is_builtin,
                planner_client_id, planner_model_id, planner_reasoning_effort, planner_custom_params, planner_responsibility,
                execution_rules, synced_clients_json, created_at, updated_at
             ) VALUES (
                'builtin-master-fullstack-review', 'Modified Builtin', 'Edited', 1,
                'codex', '', 'high', '', '',
                '', '[]', '2026-01-01T00:00:00Z', '2026-06-01T00:00:00Z'
             )",
            [],
        )
        .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0017_clear_unmodified_builtin_workflow.sql"
        ))
        .unwrap();
        let kept_modified: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM workflows WHERE id = 'builtin-master-fullstack-review'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept_modified, 1);

        // Unmodified timestamp, even if bound to a project -> preserved
        conn.execute(
            "UPDATE workflows SET updated_at = '2026-01-01T00:00:00Z' WHERE id = 'builtin-master-fullstack-review'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO projects (id, name, slug, status, last_activity_at, created_at, updated_at)
             VALUES ('p-test', 'P', 'p-test', 'in_progress', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO workflow_project_bindings (workflow_id, project_id, created_at)
             VALUES ('builtin-master-fullstack-review', 'p-test', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0017_clear_unmodified_builtin_workflow.sql"
        ))
        .unwrap();
        let kept_bound: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM workflows WHERE id = 'builtin-master-fullstack-review'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept_bound, 1);
    }
}
