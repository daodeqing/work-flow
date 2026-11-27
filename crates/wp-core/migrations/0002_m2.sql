-- M2 schema additions: backup batch grouping and SSOT skills metadata table

ALTER TABLE sync_backups ADD COLUMN batch_id TEXT;
CREATE INDEX IF NOT EXISTS idx_sync_backups_batch ON sync_backups(batch_id);
UPDATE sync_backups SET batch_id = id WHERE batch_id IS NULL;

CREATE TABLE IF NOT EXISTS ssot_skills (
    name TEXT PRIMARY KEY,
    description TEXT NOT NULL DEFAULT '',
    source_client TEXT CHECK(source_client IS NULL OR source_client IN ('antigravity', 'codex', 'cindy', 't3', 'claude', 'manual')),
    ssot_path TEXT NOT NULL,
    canonical_origin TEXT,
    imported_at TEXT NOT NULL
);
