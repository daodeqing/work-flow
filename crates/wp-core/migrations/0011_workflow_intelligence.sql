-- Migration 0011: Workflow Intelligence, Habits, Skill Reputation, Read-Only AI Advisor & Practical Utilities

ALTER TABLE sessions ADD COLUMN primary_model TEXT;
ALTER TABLE sessions ADD COLUMN models_json TEXT NOT NULL DEFAULT '{}';
ALTER TABLE sessions ADD COLUMN skills_used_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE sessions ADD COLUMN git_branch TEXT;
ALTER TABLE sessions ADD COLUMN active_hour INTEGER;
ALTER TABLE sessions ADD COLUMN token_estimate INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_sessions_primary_model ON sessions(primary_model);
CREATE INDEX IF NOT EXISTS idx_sessions_active_hour ON sessions(active_hour);
CREATE INDEX IF NOT EXISTS idx_sessions_git_branch ON sessions(git_branch);

CREATE TABLE IF NOT EXISTS session_snippets (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    client TEXT NOT NULL,
    workspace_path TEXT,
    language TEXT NOT NULL DEFAULT 'text',
    kind TEXT NOT NULL DEFAULT 'code',
    content TEXT NOT NULL,
    session_updated_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_session_snippets_session ON session_snippets(session_id);
CREATE INDEX IF NOT EXISTS idx_session_snippets_lang ON session_snippets(language, kind);

CREATE TABLE IF NOT EXISTS skill_intel_cache (
    slug TEXT PRIMARY KEY NOT NULL,
    source_repo TEXT,
    github_stars INTEGER,
    github_forks INTEGER,
    github_watchers INTEGER,
    github_open_issues INTEGER,
    github_archived INTEGER NOT NULL DEFAULT 0,
    github_license TEXT,
    github_pushed_at TEXT,
    github_description TEXT,
    github_topics_json TEXT NOT NULL DEFAULT '[]',
    community_issues_json TEXT NOT NULL DEFAULT '[]',
    similar_repos_json TEXT NOT NULL DEFAULT '[]',
    external_reviews_json TEXT NOT NULL DEFAULT '[]',
    fetch_status TEXT NOT NULL DEFAULT 'ok',
    fetch_error TEXT,
    fetched_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS skill_user_reviews (
    slug TEXT PRIMARY KEY NOT NULL,
    rating INTEGER CHECK (rating IS NULL OR (rating >= 1 AND rating <= 5)),
    verdict TEXT NOT NULL DEFAULT 'unrated',
    tags_json TEXT NOT NULL DEFAULT '[]',
    notes TEXT NOT NULL DEFAULT '',
    custom_repo_url TEXT,
    custom_review_url TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS advisor_reports (
    id TEXT PRIMARY KEY NOT NULL,
    report_kind TEXT NOT NULL,
    target_id TEXT,
    title TEXT NOT NULL,
    backend_label TEXT NOT NULL,
    model_id TEXT NOT NULL,
    prompt_fingerprint TEXT NOT NULL DEFAULT '',
    estimated_input_tokens INTEGER NOT NULL DEFAULT 0,
    content_markdown TEXT NOT NULL,
    structured_json TEXT NOT NULL DEFAULT '{}',
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_advisor_reports_kind_target
    ON advisor_reports(report_kind, target_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_advisor_reports_fingerprint
    ON advisor_reports(report_kind, prompt_fingerprint, created_at DESC);

CREATE TABLE IF NOT EXISTS advisor_conversations (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    context_kind TEXT NOT NULL DEFAULT 'global',
    context_target_id TEXT,
    backend_id TEXT,
    model_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_advisor_conversations_updated
    ON advisor_conversations(updated_at DESC);

CREATE TABLE IF NOT EXISTS advisor_messages (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES advisor_conversations(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_advisor_messages_conv
    ON advisor_messages(conversation_id, created_at ASC);

CREATE TABLE IF NOT EXISTS habit_experience_cards (
    id TEXT PRIMARY KEY NOT NULL,
    category TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    evidence_json TEXT NOT NULL DEFAULT '[]',
    suggested_rule_text TEXT,
    source TEXT NOT NULL DEFAULT 'deterministic',
    pinned INTEGER NOT NULL DEFAULT 0,
    dismissed INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_habit_experience_cards_pinned
    ON habit_experience_cards(dismissed, pinned DESC, updated_at DESC);

CREATE TABLE IF NOT EXISTS work_mode_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    icon TEXT NOT NULL DEFAULT 'code',
    project_slugs_json TEXT NOT NULL DEFAULT '[]',
    preferred_backend_id TEXT,
    preferred_model_id TEXT,
    pinned_skills_json TEXT NOT NULL DEFAULT '[]',
    pinned_prompt_ids_json TEXT NOT NULL DEFAULT '[]',
    is_active INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS config_snapshots (
    id TEXT PRIMARY KEY NOT NULL,
    label TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    snapshot_dir TEXT NOT NULL,
    clients_json TEXT NOT NULL DEFAULT '[]',
    skills_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_config_snapshots_created
    ON config_snapshots(created_at DESC);

CREATE TABLE IF NOT EXISTS session_feedback_tags (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    outcome TEXT NOT NULL DEFAULT 'smooth',
    task_category TEXT NOT NULL DEFAULT 'general',
    note TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);
