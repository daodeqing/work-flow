ALTER TABLE projects ADD COLUMN github_repo TEXT;

CREATE TABLE IF NOT EXISTS github_account (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    token TEXT NOT NULL DEFAULT '',
    username TEXT,
    repos_json TEXT NOT NULL DEFAULT '[]',
    repos_fetched_at TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS github_repo_cache (
    repo_full_name TEXT PRIMARY KEY,
    snapshot_json TEXT NOT NULL,
    fetched_at TEXT NOT NULL
);
