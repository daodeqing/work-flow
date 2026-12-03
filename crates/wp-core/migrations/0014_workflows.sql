-- Migration 0014: Multi-workflow configuration, project bindings, custom models/clients, and custom handoff client labels

CREATE TABLE IF NOT EXISTS workflows (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    is_builtin INTEGER NOT NULL DEFAULT 0,
    planner_client_id TEXT NOT NULL DEFAULT 'claude',
    planner_model_id TEXT NOT NULL DEFAULT '',
    planner_reasoning_effort TEXT NOT NULL DEFAULT 'high',
    planner_custom_params TEXT NOT NULL DEFAULT '',
    planner_responsibility TEXT NOT NULL DEFAULT '',
    execution_rules TEXT NOT NULL DEFAULT '',
    synced_clients_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_workflows_builtin_updated
    ON workflows(is_builtin DESC, updated_at DESC, created_at DESC);

CREATE TABLE IF NOT EXISTS workflow_subagents (
    id TEXT PRIMARY KEY NOT NULL,
    workflow_id TEXT NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL,
    responsibility TEXT NOT NULL DEFAULT '',
    is_readonly INTEGER NOT NULL DEFAULT 0,
    client_id TEXT NOT NULL DEFAULT '',
    model_id TEXT NOT NULL DEFAULT '',
    reasoning_effort TEXT NOT NULL DEFAULT 'high',
    custom_params TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_workflow_subagents_wf_order
    ON workflow_subagents(workflow_id, sort_order ASC, id ASC);

CREATE TABLE IF NOT EXISTS workflow_project_bindings (
    workflow_id TEXT NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY (workflow_id, project_id)
);

CREATE INDEX IF NOT EXISTS idx_workflow_bindings_project
    ON workflow_project_bindings(project_id, created_at ASC);

CREATE TABLE IF NOT EXISTS custom_models (
    id TEXT PRIMARY KEY NOT NULL,
    client_id TEXT,
    model_id TEXT NOT NULL,
    display_name TEXT NOT NULL DEFAULT '',
    reasoning_effort TEXT,
    params_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_custom_models_client_model
    ON custom_models(client_id, model_id);

CREATE TABLE IF NOT EXISTS custom_clients (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    cli_command TEXT NOT NULL DEFAULT '',
    launch_args_template TEXT NOT NULL DEFAULT '',
    rule_file_path TEXT NOT NULL DEFAULT '',
    rule_format TEXT NOT NULL DEFAULT 'markdown_managed'
        CHECK(rule_format IN ('markdown_managed', 'dedicated_file')),
    mcp_config_path TEXT,
    mcp_config_format TEXT
        CHECK(mcp_config_format IS NULL OR mcp_config_format IN ('json_mcp_servers', 'toml_mcp_servers')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

ALTER TABLE handoffs ADD COLUMN client_label TEXT;
ALTER TABLE projects ADD COLUMN latest_client_label TEXT;

INSERT OR IGNORE INTO workflows (
    id, name, description, is_builtin,
    planner_client_id, planner_model_id, planner_reasoning_effort, planner_custom_params, planner_responsibility,
    execution_rules, synced_clients_json, created_at, updated_at
) VALUES (
    'builtin-master-fullstack-review',
    '主控统筹 + 全栈实现 + 跨模型独立复核 + 周期检查（参考模板）',
    '内置可编辑默认参考工作流：先提交任务计划、验收标准和规范到主分支；在隔离工作副本和临时分支开发并交付实际测试证据；前后端分别由全新只读检查子代理独立审核；每 4–5 个任务做一次全局只读清理检查并核实真问题后再修复；全部通过后主控重跑全量测试与界面/关键流程实测再合并主分支、保留归档分支记录并更新文档。',
    1,
    'claude',
    '',
    'high',
    '',
    '主控统筹规划：拆解任务并先提交任务计划、验收标准和规范到主分支；为写代码任务分配隔离的工作副本和临时分支；协调全栈实现与跨模型只读复核；每完成 4–5 个任务安排全局只读清理检查并核实真问题；全部通过后重跑全量测试与界面/关键流程实测，确认无误再合并主分支、保留归档分支记录并更新文档。',
    '1. 先提交任务计划、验收标准和规范到主分支；
2. 写代码在隔离的工作副本和临时分支中进行，不互相干扰；
3. 交付时必须附上实际运行测试的命令和结果；
4. 同一任务返工继续用原对话，新任务开新对话隔离上下文；
5. 前端与后端改动分别由全新的只读检查子代理独立审核，发现问题退回原执行者修改并再次复核；
6. 每完成 4–5 个任务做一次全局只读清理检查（查死代码、重复代码、无用资源等，核实真问题后再派工修复）；
7. 全部通过后由主控重跑全量测试与界面/关键流程实测，确认无误再合并主分支、保留归档分支记录并更新文档。',
    '[]',
    '2026-01-01T00:00:00Z',
    '2026-01-01T00:00:00Z'
);

INSERT OR IGNORE INTO workflow_subagents (
    id, workflow_id, sort_order, name, responsibility, is_readonly, client_id, model_id, reasoning_effort, custom_params
) VALUES
(
    'builtin-sub-fullstack-impl',
    'builtin-master-fullstack-review',
    1,
    '全栈实现执行者',
    '在隔离的工作副本和临时分支中完成前后端代码实现，不互相干扰；交付时必须附上实际运行测试的命令和结果；同一任务返工继续用原对话，新任务开新对话隔离上下文。',
    0,
    'codex',
    '',
    'high',
    ''
),
(
    'builtin-sub-frontend-review',
    'builtin-master-fullstack-review',
    2,
    '前端只读检查子代理',
    '在全新对话中以只读模式（不改代码，优先使用跨模型独立视角）独立审核前端改动、交互体验、通俗文案与界面规范；发现问题退回原执行者修改并再次复核。',
    1,
    'claude',
    '',
    'high',
    ''
),
(
    'builtin-sub-backend-review',
    'builtin-master-fullstack-review',
    3,
    '后端只读检查子代理',
    '在全新对话中以只读模式（不改代码，优先使用跨模型独立视角）独立审核后端改动、架构解耦、数据安全与测试有效性；发现问题退回原执行者修改并再次复核。',
    1,
    'codex',
    '',
    'xhigh',
    ''
),
(
    'builtin-sub-periodic-cleanup',
    'builtin-master-fullstack-review',
    4,
    '周期全局清理检查',
    '每完成 4–5 个任务做一次全局只读清理检查，排查死代码、重复代码、无用资源与遗留配置并输出问题清单。',
    1,
    'codex',
    '',
    'high',
    ''
),
(
    'builtin-sub-cleanup-verifier',
    'builtin-master-fullstack-review',
    5,
    '清理问题核实官',
    '以只读模式对照真实调用链逐条核实周期清理检查发现的问题，区分真问题与误报，核实真问题后再派工修复。',
    1,
    'claude',
    '',
    'high',
    ''
);
