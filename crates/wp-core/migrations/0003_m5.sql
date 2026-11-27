-- M5 cloud relay remote notes storage

CREATE TABLE IF NOT EXISTS remote_notes (
    id TEXT PRIMARY KEY,
    relay_seq INTEGER NOT NULL UNIQUE,
    project_slug TEXT NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
    content TEXT NOT NULL,
    source_device TEXT,
    created_at TEXT NOT NULL,
    synced_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_remote_notes_project
    ON remote_notes(project_id, created_at DESC);
