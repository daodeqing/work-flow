CREATE TABLE IF NOT EXISTS skill_routing_policies (
    slug TEXT PRIMARY KEY,
    mode TEXT NOT NULL DEFAULT 'pinned' CHECK (mode IN ('pinned', 'routed', 'disabled')),
    name TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    source_path TEXT NOT NULL DEFAULT '',
    is_symlink_source INTEGER NOT NULL DEFAULT 0,
    vault_path TEXT,
    detached_targets_json TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_skill_routing_mode ON skill_routing_policies(mode);
