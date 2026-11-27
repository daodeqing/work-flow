-- Store exact per-client discovered session counts for analytics distribution charts

ALTER TABLE project_discovery_meta ADD COLUMN client_session_counts_json TEXT NOT NULL DEFAULT '{}';
