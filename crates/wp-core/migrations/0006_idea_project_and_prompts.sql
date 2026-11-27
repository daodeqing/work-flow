-- Project-bound ideas and personalized prompt presets for 4-client sync

ALTER TABLE ideas ADD COLUMN project_id TEXT NULL REFERENCES projects(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS idx_ideas_project_id
    ON ideas(project_id);

CREATE TABLE IF NOT EXISTS prompt_presets (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    category TEXT NOT NULL DEFAULT 'general',
    content TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    target_clients_json TEXT NOT NULL DEFAULT '["antigravity","codex","claude","t3"]',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_prompt_presets_enabled
    ON prompt_presets(enabled, updated_at DESC);
