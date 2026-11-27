-- Initial schema for Work Platform local control-plane database (SQLite WAL + FTS5 trigram)

CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    status TEXT NOT NULL CHECK(status IN ('incubating', 'in_progress', 'paused', 'completed', 'archived')),
    next_action TEXT,
    local_path TEXT,
    canonical_path TEXT,
    quick_commands_json TEXT NOT NULL DEFAULT '[]',
    stale_threshold_days INTEGER,
    last_activity_at TEXT NOT NULL,
    latest_handoff_summary TEXT,
    latest_client_source TEXT CHECK(latest_client_source IS NULL OR latest_client_source IN ('antigravity', 'codex', 'cindy', 't3', 'claude', 'manual')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_canonical_active
    ON projects(canonical_path)
    WHERE canonical_path IS NOT NULL AND status != 'archived';

CREATE INDEX IF NOT EXISTS idx_projects_status ON projects(status);

CREATE TABLE IF NOT EXISTS project_status_events (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    from_status TEXT,
    to_status TEXT NOT NULL CHECK(to_status IN ('incubating', 'in_progress', 'paused', 'completed', 'archived')),
    note TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_status_events_project_time
    ON project_status_events(project_id, created_at);

CREATE TABLE IF NOT EXISTS ideas (
    id TEXT PRIMARY KEY,
    local_seq INTEGER,
    relay_seq INTEGER,
    source TEXT NOT NULL DEFAULT 'local',
    source_device TEXT,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    tags_json TEXT NOT NULL DEFAULT '[]',
    project_hint TEXT,
    status TEXT NOT NULL DEFAULT 'inbox' CHECK(status IN ('inbox', 'incubated', 'archived')),
    incubated_project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_ideas_remote_seq
    ON ideas(relay_seq)
    WHERE relay_seq IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_ideas_status_created
    ON ideas(status, created_at DESC);

CREATE TABLE IF NOT EXISTS idea_tags (
    idea_id TEXT NOT NULL REFERENCES ideas(id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (idea_id, tag)
);

CREATE INDEX IF NOT EXISTS idx_idea_tags_tag ON idea_tags(tag);

CREATE VIRTUAL TABLE IF NOT EXISTS ideas_fts USING fts5(
    title,
    body,
    tags_json,
    content='ideas',
    content_rowid='rowid',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS ideas_ai AFTER INSERT ON ideas BEGIN
    INSERT INTO ideas_fts(rowid, title, body, tags_json)
    VALUES (new.rowid, new.title, new.body, new.tags_json);
END;

CREATE TRIGGER IF NOT EXISTS ideas_ad AFTER DELETE ON ideas BEGIN
    INSERT INTO ideas_fts(ideas_fts, rowid, title, body, tags_json)
    VALUES ('delete', old.rowid, old.title, old.body, old.tags_json);
END;

CREATE TRIGGER IF NOT EXISTS ideas_au AFTER UPDATE ON ideas BEGIN
    INSERT INTO ideas_fts(ideas_fts, rowid, title, body, tags_json)
    VALUES ('delete', old.rowid, old.title, old.body, old.tags_json);
    INSERT INTO ideas_fts(rowid, title, body, tags_json)
    VALUES (new.rowid, new.title, new.body, new.tags_json);
END;

CREATE TABLE IF NOT EXISTS handoffs (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    client_source TEXT NOT NULL CHECK(client_source IN ('antigravity', 'codex', 'cindy', 't3', 'claude', 'manual')),
    summary_lines_json TEXT NOT NULL,
    decision TEXT,
    next_action TEXT,
    capsule_text TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_handoffs_project_time
    ON handoffs(project_id, created_at DESC);

CREATE TABLE IF NOT EXISTS git_snapshots (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    repo_path TEXT NOT NULL,
    head_oid TEXT,
    branch TEXT,
    dirty INTEGER NOT NULL DEFAULT 0,
    changed_files_count INTEGER NOT NULL DEFAULT 0,
    untracked_count INTEGER NOT NULL DEFAULT 0,
    insertions INTEGER NOT NULL DEFAULT 0,
    deletions INTEGER NOT NULL DEFAULT 0,
    summary TEXT NOT NULL DEFAULT '',
    files_json TEXT NOT NULL DEFAULT '[]',
    wip_ref TEXT,
    wip_oid TEXT,
    note TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_git_snapshots_project_time
    ON git_snapshots(project_id, created_at DESC);

CREATE TABLE IF NOT EXISTS knowledge_promotions (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    source_file TEXT NOT NULL,
    source_entry_title TEXT NOT NULL,
    source_entry_body TEXT NOT NULL,
    target_type TEXT NOT NULL,
    target_name TEXT NOT NULL,
    target_path TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_kp_dedup
    ON knowledge_promotions(entry_hash, target_type, target_name);

CREATE TABLE IF NOT EXISTS sync_backups (
    id TEXT PRIMARY KEY,
    client TEXT NOT NULL,
    operation TEXT NOT NULL,
    target_path TEXT NOT NULL,
    backup_path TEXT NOT NULL,
    original_sha256 TEXT,
    existed_before INTEGER NOT NULL DEFAULT 1,
    rolled_back INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    client TEXT NOT NULL CHECK(client IN ('antigravity', 'codex', 'cindy', 't3', 'claude', 'manual')),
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
    indexed_at TEXT NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS sessions_fts USING fts5(
    title,
    workspace_path,
    preview,
    body_text,
    content='sessions',
    content_rowid='rowid',
    tokenize='trigram'
);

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

CREATE TABLE IF NOT EXISTS sync_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
