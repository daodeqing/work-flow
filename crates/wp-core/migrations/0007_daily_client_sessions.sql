-- Store exact per-day, per-client discovered session counts for 14-day multi-client trend charts

ALTER TABLE project_discovery_meta ADD COLUMN daily_client_sessions_json TEXT NOT NULL DEFAULT '{}';
