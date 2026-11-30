-- Migration 0012: Covering & ordering indexes on sessions to prevent scanning
-- large body_text overflow chains on startup, listing, analytics, and indexing.

CREATE INDEX IF NOT EXISTS idx_sessions_parser_version
    ON sessions(parser_version);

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
