-- Migration 0015: Track workflow sync batches so rollback reconciles workflows.synced_clients_json

CREATE TABLE IF NOT EXISTS workflow_sync_batches (
    batch_id TEXT PRIMARY KEY NOT NULL,
    workflow_id TEXT NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    previous_synced_clients_json TEXT NOT NULL DEFAULT '[]',
    batch_clients_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_workflow_sync_batches_wf
    ON workflow_sync_batches(workflow_id, created_at DESC);
