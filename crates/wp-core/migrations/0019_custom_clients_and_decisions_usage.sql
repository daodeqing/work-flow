ALTER TABLE custom_clients ADD COLUMN skills_dir TEXT NOT NULL DEFAULT '';
ALTER TABLE custom_clients ADD COLUMN sessions_dir TEXT NOT NULL DEFAULT '';
ALTER TABLE custom_clients ADD COLUMN override_builtin_id TEXT NOT NULL DEFAULT '';

CREATE TABLE IF NOT EXISTS decisions_usage_logs (
    id TEXT PRIMARY KEY NOT NULL,
    key_hash TEXT NOT NULL,
    feature TEXT NOT NULL,
    model TEXT NOT NULL,
    endpoint TEXT NOT NULL,
    status_code INTEGER NOT NULL,
    ok INTEGER NOT NULL,
    rate_limited INTEGER NOT NULL DEFAULT 0,
    latency_ms INTEGER NOT NULL DEFAULT 0,
    prompt_tokens INTEGER NOT NULL DEFAULT 0,
    total_tokens INTEGER NOT NULL DEFAULT 0,
    upstream_limit INTEGER,
    upstream_remaining INTEGER,
    upstream_reset TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_decisions_usage_key_created
    ON decisions_usage_logs(key_hash, created_at DESC);

CREATE TABLE IF NOT EXISTS client_diagnostic_dismissals (
    client_id TEXT NOT NULL,
    code TEXT NOT NULL,
    dismissed_at TEXT NOT NULL,
    PRIMARY KEY (client_id, code)
);

-- Allow sessions.client to store extended built-in clients (e.g. gemini_cli, cursor, opencode)
-- and user-defined custom client IDs without CHECK constraint failures.
CREATE TABLE sessions_v19_new (
    id TEXT PRIMARY KEY,
    client TEXT NOT NULL,
    external_session_id TEXT NOT NULL,
    title TEXT NOT NULL,
    workspace_path TEXT,
    source_path TEXT NOT NULL UNIQUE,
    source_mtime INTEGER NOT NULL,
    source_size INTEGER NOT NULL,
    source_sha256 TEXT NOT NULL,
    message_count INTEGER NOT NULL DEFAULT 0,
    preview TEXT NOT NULL DEFAULT '',
    body_text TEXT NOT NULL DEFAULT '',
    session_updated_at TEXT,
    indexed_at TEXT NOT NULL,
    parser_version INTEGER NOT NULL DEFAULT 1,
    primary_model TEXT,
    models_json TEXT NOT NULL DEFAULT '{}',
    skills_used_json TEXT NOT NULL DEFAULT '[]',
    git_branch TEXT,
    active_hour INTEGER,
    token_estimate INTEGER NOT NULL DEFAULT 0
);

INSERT INTO sessions_v19_new(
    rowid, id, client, external_session_id, title, workspace_path,
    source_path, source_mtime, source_size, source_sha256,
    message_count, preview, body_text, session_updated_at, indexed_at,
    parser_version, primary_model, models_json, skills_used_json,
    git_branch, active_hour, token_estimate
)
SELECT
    rowid, id, client, external_session_id, title, workspace_path,
    source_path, source_mtime, source_size, source_sha256,
    message_count, preview, body_text, session_updated_at, indexed_at,
    parser_version, primary_model, models_json, skills_used_json,
    git_branch, active_hour, token_estimate
FROM sessions;

DROP TABLE sessions;
ALTER TABLE sessions_v19_new RENAME TO sessions;

CREATE TRIGGER IF NOT EXISTS sessions_ai AFTER INSERT ON sessions BEGIN
    INSERT INTO sessions_fts(rowid, title, workspace_path, preview, body_text)
    VALUES (new.rowid, new.title, COALESCE(new.workspace_path, ''), new.preview, new.body_text);
END;

CREATE TRIGGER IF NOT EXISTS sessions_ad AFTER DELETE ON sessions BEGIN
    INSERT INTO sessions_fts(sessions_fts, rowid, title, workspace_path, preview, body_text)
    VALUES ('delete', old.rowid, old.title, COALESCE(old.workspace_path, ''), old.preview, old.body_text);
END;

CREATE TRIGGER IF NOT EXISTS sessions_au AFTER UPDATE ON sessions BEGIN
    INSERT INTO sessions_fts(sessions_fts, rowid, title, workspace_path, preview, body_text)
    VALUES ('delete', old.rowid, old.title, COALESCE(old.workspace_path, ''), old.preview, old.body_text);
    INSERT INTO sessions_fts(rowid, title, workspace_path, preview, body_text)
    VALUES (new.rowid, new.title, COALESCE(new.workspace_path, ''), new.preview, new.body_text);
END;

CREATE INDEX IF NOT EXISTS idx_sessions_primary_model ON sessions(primary_model);
CREATE INDEX IF NOT EXISTS idx_sessions_active_hour ON sessions(active_hour);
CREATE INDEX IF NOT EXISTS idx_sessions_git_branch ON sessions(git_branch);
CREATE INDEX IF NOT EXISTS idx_sessions_parser_version ON sessions(parser_version);
CREATE INDEX IF NOT EXISTS idx_sessions_updated_order
    ON sessions(COALESCE(session_updated_at, indexed_at) DESC, client);
CREATE INDEX IF NOT EXISTS idx_sessions_workspace_stats
    ON sessions(workspace_path, client, session_updated_at, source_mtime, source_path);
CREATE INDEX IF NOT EXISTS idx_sessions_index_meta
    ON sessions(
        source_path,
        parser_version,
        source_mtime,
        source_size,
        source_sha256,
        external_session_id,
        session_updated_at,
        message_count,
        title,
        preview
    );
