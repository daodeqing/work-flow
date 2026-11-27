-- Multi-client project auto-discovery metadata per tracked project

CREATE TABLE IF NOT EXISTS project_discovery_meta (
    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    session_count INTEGER NOT NULL DEFAULT 0,
    client_sources_json TEXT NOT NULL DEFAULT '[]',
    daily_sessions_json TEXT NOT NULL DEFAULT '{}',
    recent_titles_json TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL
);
