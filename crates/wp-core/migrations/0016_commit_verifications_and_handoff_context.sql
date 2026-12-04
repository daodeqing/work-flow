-- Add structured context capsule JSON column to handoffs (Wave 1 Top #4)
ALTER TABLE handoffs ADD COLUMN context_json TEXT;

-- Per-commit build / unit-test / host-test / CI verification records (Wave 1 Top #5)
CREATE TABLE IF NOT EXISTS commit_verifications (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    commit_sha TEXT NOT NULL,
    commit_short TEXT NOT NULL,
    branch TEXT,
    check_kind TEXT NOT NULL,
    status TEXT NOT NULL,
    label TEXT NOT NULL,
    command TEXT,
    exit_code INTEGER,
    summary TEXT,
    log_excerpt TEXT,
    source TEXT NOT NULL,
    external_url TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_commit_verifications_proj_sha
    ON commit_verifications(project_id, commit_sha, created_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS idx_commit_verifications_ci_unique
    ON commit_verifications(project_id, commit_sha, source, external_url)
    WHERE external_url IS NOT NULL AND external_url != '';
