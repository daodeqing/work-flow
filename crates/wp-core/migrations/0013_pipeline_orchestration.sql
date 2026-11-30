-- Migration 0013: Multi-Client Model-Agnostic Delivery Pipeline Orchestration & Audit Triage

CREATE TABLE IF NOT EXISTS pipeline_role_profiles (
    role_key TEXT PRIMARY KEY NOT NULL,
    display_name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    capability_profile_json TEXT NOT NULL DEFAULT '{}',
    preferred_client TEXT NOT NULL DEFAULT 'ecpa_api',
    execution_mode TEXT NOT NULL DEFAULT 'ecpa_api',
    model_id TEXT NOT NULL DEFAULT '',
    reasoning_effort TEXT NOT NULL DEFAULT 'high',
    sandbox_policy TEXT NOT NULL DEFAULT 'readonly',
    fallback_chain_json TEXT NOT NULL DEFAULT '[]',
    shadow_client TEXT NOT NULL DEFAULT '',
    shadow_mode TEXT NOT NULL DEFAULT '',
    shadow_model_id TEXT NOT NULL DEFAULT '',
    shadow_reasoning_effort TEXT NOT NULL DEFAULT 'high',
    system_guardrails TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);

INSERT OR IGNORE INTO pipeline_role_profiles (
    role_key, display_name, description, capability_profile_json,
    preferred_client, execution_mode, model_id, reasoning_effort, sandbox_policy,
    fallback_chain_json, shadow_client, shadow_mode, shadow_model_id, shadow_reasoning_effort,
    system_guardrails, updated_at
) VALUES
(
    'orchestrator',
    '主控统筹 (Orchestrator)',
    '需求拆解、维护自包含切片合同与工程护栏、对比前端视觉方案、终验全量测试并确认合入归档',
    '{"minContextK":128,"needsReasoning":true,"needsVision":true,"sandboxMode":"readonly"}',
    'claude',
    'cli_readonly',
    '',
    'high',
    'readonly',
    '[{"client":"antigravity","mode":"manual_dispatch","model_id":"","reasoning_effort":"high"}]',
    '', '', '', 'high',
    'Never trust self-checks; split work into self-contained slice contracts and gate merges on fresh cross-model read-only reviews and clean main verification.',
    '2026-11-30T00:00:00Z'
),
(
    'implementer',
    '全栈实施 (Implementer)',
    '在隔离 Worktree 执行视觉多方案探索、前后端功能开发与冗余清理，交付实跑命令输出证据；返工续用原线程',
    '{"minContextK":200,"needsReasoning":true,"needsVision":true,"sandboxMode":"worktree_write"}',
    'ecpa_api',
    'cli_implement',
    '',
    'high',
    'worktree_write',
    '[{"client":"codex","mode":"cli_implement","model_id":"","reasoning_effort":"high"},{"client":"antigravity","mode":"manual_dispatch","model_id":"","reasoning_effort":"high"}]',
    '', '', '', 'high',
    'Work strictly within slice allowed_globs and isolated worktree; deliver commit SHA plus real zero-exit verification outputs.',
    '2026-11-30T00:00:00Z'
),
(
    'reviewer_frontend',
    '前端只读复核 (Frontend Reviewer)',
    '全新只读线程独立复核 UI 交互、设计一致性、E07 性能红线、合同边界与本次残留冗余',
    '{"minContextK":128,"needsReasoning":true,"needsVision":true,"sandboxMode":"readonly"}',
    'claude',
    'cli_readonly',
    '',
    'high',
    'readonly',
    '[{"client":"ecpa_api","mode":"ecpa_api","model_id":"","reasoning_effort":"high"}]',
    '', '', '', 'high',
    'Fresh read-only session isolated from implementer. Every finding must cite concrete file_path and line_start.',
    '2026-11-30T00:00:00Z'
),
(
    'reviewer_backend',
    '后端只读复核 (Backend Reviewer)',
    '全新只读线程独立复核 Rust/SQL 分层解耦、防硬编码、安全边界、测试有效性及本次残留冗余',
    '{"minContextK":128,"needsReasoning":true,"needsVision":false,"sandboxMode":"readonly"}',
    'codex',
    'cli_readonly',
    '',
    'max',
    'readonly',
    '[{"client":"ecpa_api","mode":"ecpa_api","model_id":"","reasoning_effort":"xhigh"}]',
    '', '', '', 'high',
    'Fresh ephemeral read-only sandbox (--sandbox read-only --ephemeral). Verify tests actually assert behavior and check security/decoupling.',
    '2026-11-30T00:00:00Z'
),
(
    'auditor_hygiene',
    '周期只读体检 (Hygiene Auditor)',
    '每完成 4-5 个切片触发全局只读巡检，查死代码、重复实现、废弃资源/测试、无障碍与扩展性',
    '{"minContextK":200,"needsReasoning":true,"needsVision":false,"sandboxMode":"readonly"}',
    'codex',
    'cli_readonly',
    '',
    'max',
    'readonly',
    '[{"client":"ecpa_api","mode":"ecpa_api","model_id":"","reasoning_effort":"high"}]',
    '', '', '', 'high',
    'Strictly read-only audit; inspect cross-slice dead code, duplicated helpers, stale tests/docs, accessibility, and extensibility.',
    '2026-11-30T00:00:00Z'
),
(
    'verifier_triage',
    '去伪存真核实官 (Verifier Triage)',
    '全新只读子代理逐条查证审计报告的真实调用链与上下文，判定核实有效或误报剔除',
    '{"minContextK":128,"needsReasoning":true,"needsVision":false,"sandboxMode":"readonly"}',
    'claude',
    'cli_readonly',
    '',
    'high',
    'readonly',
    '[{"client":"codex","mode":"cli_readonly","model_id":"","reasoning_effort":"high"}]',
    '', '', '', 'high',
    'Verify each raw finding against actual callers/tests before dispatching cleanup work; reject false positives explicitly.',
    '2026-11-30T00:00:00Z'
);

CREATE TABLE IF NOT EXISTS pipeline_runs (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    tier TEXT NOT NULL DEFAULT 'standard',
    plan_doc_path TEXT NOT NULL DEFAULT '.workflow/plans/pipeline.md',
    base_branch TEXT NOT NULL DEFAULT 'main',
    completed_slices_since_audit INTEGER NOT NULL DEFAULT 0,
    audit_cadence INTEGER NOT NULL DEFAULT 4,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pipeline_runs_project
    ON pipeline_runs(project_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS pipeline_slices (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL REFERENCES pipeline_runs(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    title TEXT NOT NULL,
    scope_kind TEXT NOT NULL DEFAULT 'fullstack',
    contract_markdown TEXT NOT NULL DEFAULT '',
    allowed_globs_json TEXT NOT NULL DEFAULT '[]',
    forbidden_globs_json TEXT NOT NULL DEFAULT '[]',
    depends_on_json TEXT NOT NULL DEFAULT '[]',
    guardrails_markdown TEXT NOT NULL DEFAULT '',
    acceptance_criteria_json TEXT NOT NULL DEFAULT '[]',
    design_options_json TEXT NOT NULL DEFAULT '[]',
    design_selected_option TEXT NOT NULL DEFAULT '',
    design_decision_note TEXT NOT NULL DEFAULT '',
    worktree_path TEXT,
    branch_name TEXT,
    implementer_client TEXT,
    implementer_model TEXT,
    implementer_session_id TEXT,
    evidence_commands_json TEXT NOT NULL DEFAULT '[]',
    evidence_commit_sha TEXT,
    preflight_report_json TEXT NOT NULL DEFAULT '{}',
    main_verify_commands_json TEXT NOT NULL DEFAULT '[]',
    runtime_smoke_confirmed INTEGER NOT NULL DEFAULT 0,
    merge_commit_sha TEXT,
    archive_ref TEXT,
    rework_count INTEGER NOT NULL DEFAULT 0,
    required_reviews_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'draft_contract',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pipeline_slices_run_seq
    ON pipeline_slices(run_id, seq);

CREATE TABLE IF NOT EXISTS pipeline_reviews (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL REFERENCES pipeline_runs(id) ON DELETE CASCADE,
    slice_id TEXT REFERENCES pipeline_slices(id) ON DELETE CASCADE,
    review_kind TEXT NOT NULL,
    role_key TEXT NOT NULL,
    reviewer_client TEXT NOT NULL,
    reviewer_mode TEXT NOT NULL DEFAULT 'cli_readonly',
    reviewer_model TEXT NOT NULL DEFAULT '',
    reviewer_reasoning_effort TEXT NOT NULL DEFAULT 'high',
    reviewer_session_id TEXT,
    reviewed_commit_sha TEXT,
    is_shadow INTEGER NOT NULL DEFAULT 0,
    same_family_warning INTEGER NOT NULL DEFAULT 0,
    verdict TEXT NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    raw_output TEXT NOT NULL DEFAULT '',
    duration_ms INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pipeline_reviews_slice_shadow
    ON pipeline_reviews(slice_id, is_shadow, created_at DESC);

CREATE TABLE IF NOT EXISTS pipeline_findings (
    id TEXT PRIMARY KEY NOT NULL,
    review_id TEXT NOT NULL REFERENCES pipeline_reviews(id) ON DELETE CASCADE,
    slice_id TEXT REFERENCES pipeline_slices(id) ON DELETE CASCADE,
    severity TEXT NOT NULL DEFAULT 'medium',
    category TEXT NOT NULL DEFAULT 'logic',
    file_path TEXT,
    line_start INTEGER,
    line_end INTEGER,
    title TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    evidence_snippet TEXT,
    fix_hint TEXT,
    grounding_status TEXT NOT NULL DEFAULT 'ungrounded',
    triage_status TEXT NOT NULL DEFAULT 'raw',
    triage_note TEXT,
    verified_by_session_id TEXT,
    spawned_slice_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pipeline_findings_review
    ON pipeline_findings(review_id);
CREATE INDEX IF NOT EXISTS idx_pipeline_findings_triage
    ON pipeline_findings(triage_status, slice_id);
