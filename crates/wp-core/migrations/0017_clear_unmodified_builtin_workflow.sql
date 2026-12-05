-- Migration 0017: Remove the untouched legacy built-in workflow seed so fresh/clean workspaces start empty
-- and users pick templates on demand. Any user-modified, synced, or project-bound workflow is preserved.

DELETE FROM workflows
WHERE id = 'builtin-master-fullstack-review'
  AND is_builtin = 1
  AND updated_at = '2026-01-01T00:00:00Z'
  AND synced_clients_json = '[]'
  AND NOT EXISTS (
    SELECT 1 FROM workflow_project_bindings
    WHERE workflow_id = 'builtin-master-fullstack-review'
  );
