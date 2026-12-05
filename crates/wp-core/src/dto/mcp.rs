use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::context::ContextBudgetSummary;
use super::git::GitUncommittedWarning;
use super::projects::{HandoffContextDto, HandoffDto, ProjectSummaryRef};
use super::workflows::WorkflowConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureIdeaInput {
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub project_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CaptureIdeaOutput {
    pub idea_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetProjectContextInput {
    pub project_slug_or_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GetProjectContextOutput {
    pub project: ProjectSummaryRef,
    pub status_md: String,
    pub recent_handoffs: Vec<HandoffDto>,
    pub pending_next_action: Option<String>,
    pub git_uncommitted_warning: GitUncommittedWarning,
    pub context_budget: ContextBudgetSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoffUpdateInput {
    pub project_slug_or_path: String,
    pub summary_lines: Vec<String>,
    #[serde(default)]
    pub next_action: Option<String>,
    pub client_source: String,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub context: Option<HandoffContextDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffUpdateOutput {
    pub handoff_id: String,
    pub status_updated: bool,
    pub synced_targets: Vec<String>,
    pub capsule: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemorySearchScope {
    #[default]
    All,
    Memory,
    Decisions,
    Sessions,
    Ideas,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMemoryInput {
    pub query: String,
    #[serde(default)]
    pub scope: Option<MemorySearchScope>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryHitDto {
    pub source_type: String,
    pub source_path: String,
    pub project_slug: Option<String>,
    pub timestamp: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchMemoryOutput {
    pub hits: Vec<MemoryHitDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GetWorkflowBriefInput {
    #[serde(default)]
    pub project_slug_or_path: Option<String>,
    #[serde(default)]
    pub include_experiences: Option<bool>,
    #[serde(default)]
    pub include_skill_hints: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GetWorkflowBriefOutput {
    pub health_score: u8,
    pub dominant_client: Option<String>,
    pub dominant_model: Option<String>,
    pub wip_summary: String,
    pub project_slug: Option<String>,
    pub next_steps: Vec<String>,
    pub pinned_experiences: Vec<String>,
    pub skill_hints: Vec<String>,
    pub latest_advisor_summary: Option<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkflowListInput {
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowListOutput {
    pub workflows: Vec<WorkflowConfig>,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowGetInput {
    pub workflow_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowGetOutput {
    pub workflow: WorkflowConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkflowGetForProjectInput {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub project_slug_or_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowGetForProjectOutput {
    pub project: ProjectSummaryRef,
    pub workflows: Vec<WorkflowConfig>,
    pub total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_workflow: Option<WorkflowConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowVerifyInput {
    pub workflow_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowDispatchSubagentInput {
    pub workflow_id: String,
    #[serde(default)]
    pub subagent_id: Option<String>,
    #[serde(default)]
    pub subagent_name: Option<String>,
    pub task_prompt: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub timeout_sec: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecordVerificationInput {
    pub project_slug_or_path: String,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    pub check_kind: String,
    pub status: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub log_excerpt: Option<String>,
}

pub fn mcp_tools_schema() -> Vec<Value> {
    vec![
        json!({
            "name": "capture_idea",
            "description": "Capture a new idea into the Work Platform Idea Inbox.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["title"],
                "properties": {
                    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "body": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "project_hint": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "get_project_context",
            "description": "Fetch active STATUS.md, recent handoffs, uncommitted git warning, and context budget for a project.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["project_slug_or_path"],
                "properties": {
                    "project_slug_or_path": { "type": "string", "minLength": 1 }
                }
            }
        }),
        json!({
            "name": "handoff_update",
            "description": "Record a 3-5 line cross-client handoff summary, update STATUS.md, and sync managed blocks.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["project_slug_or_path", "summary_lines", "client_source"],
                "properties": {
                    "project_slug_or_path": { "type": "string", "minLength": 1 },
                    "summary_lines": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 3,
                        "maxItems": 5
                    },
                    "next_action": { "type": "string" },
                    "client_source": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Client identifier (e.g. antigravity, codex, cindy, t3, claude, manual, or any custom client ID)."
                    },
                    "decision": { "type": "string" },
                    "context": {
                        "type": "object",
                        "properties": {
                            "branch": { "type": "string" },
                            "last_test_command": { "type": "string" },
                            "last_test_result": { "type": "string" },
                            "changed_files": { "type": "array", "items": { "type": "string" } },
                            "session_id": { "type": "string" },
                            "client": { "type": "string" },
                            "sub_path": { "type": "string" }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "search_memory",
            "description": "Search across project MEMORY.md, DECISIONS.md, indexed sessions, and ideas.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "minLength": 1 },
                    "scope": {
                        "type": "string",
                        "enum": ["all", "memory", "decisions", "sessions", "ideas"],
                        "default": "all"
                    },
                    "project_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
                }
            }
        }),
        json!({
            "name": "get_workflow_brief",
            "description": "Read-only advisor brief: workflow health score, next steps, pinned experiences, dominant model, and skill hints.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "project_slug_or_path": { "type": "string" },
                    "include_experiences": { "type": "boolean", "default": true },
                    "include_skill_hints": { "type": "boolean", "default": true }
                }
            }
        }),
        json!({
            "name": "workflow_list",
            "description": "List all configured workflows (planner, subagents, execution rules, and bound projects), optionally filtered by project_id.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "project_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "workflow_get",
            "description": "Get full workflow configuration (planner, subagents, execution rules, bound projects, and synced clients) by workflow_id.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["workflow_id"],
                "properties": {
                    "workflow_id": { "type": "string", "minLength": 1 }
                }
            }
        }),
        json!({
            "name": "workflow_get_for_project",
            "description": "Resolve workflows bound to a project by project_id, project_path, or project_slug_or_path, returning planner, subagent roles, and execution rules.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "project_id": { "type": "string", "minLength": 1 },
                    "project_path": { "type": "string", "minLength": 1 },
                    "project_slug_or_path": { "type": "string", "minLength": 1 }
                }
            }
        }),
        json!({
            "name": "workflow_discover_clients",
            "description": "Discover locally available AI clients (Antigravity, Codex, Claude Code, T3, custom) and their real available models from ECPA, Cockpit Tools, T3 manifest, and local configs.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }
        }),
        json!({
            "name": "workflow_verify",
            "description": "Verify that a workflow configuration is genuinely ready on this machine (client detected, models present in live client catalog, single-client alignment, native agent files synced).",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["workflow_id"],
                "properties": {
                    "workflow_id": { "type": "string", "minLength": 1 }
                }
            }
        }),
        json!({
            "name": "workflow_dispatch_subagent",
            "description": "Execute a configured workflow subagent using its configured model, reasoning effort, and read-only/writable sandbox rules via local ECPA/provider API or client CLI.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["workflow_id", "task_prompt"],
                "properties": {
                    "workflow_id": { "type": "string", "minLength": 1 },
                    "subagent_id": { "type": "string" },
                    "subagent_name": { "type": "string" },
                    "task_prompt": { "type": "string", "minLength": 1, "maxLength": 32000 },
                    "working_dir": { "type": "string" },
                    "mode": { "type": "string", "enum": ["auto", "api", "cli"] },
                    "timeout_sec": { "type": "integer", "minimum": 5, "maximum": 300 }
                }
            }
        }),
        json!({
            "name": "project_record_verification",
            "description": "Record a per-commit build, unit test, lint, host test, or custom verification check (pass or fail) for a project.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["project_slug_or_path", "check_kind", "status"],
                "properties": {
                    "project_slug_or_path": { "type": "string", "minLength": 1 },
                    "commit_sha": { "type": "string" },
                    "branch": { "type": "string" },
                    "check_kind": {
                        "type": "string",
                        "enum": ["build", "test", "lint", "host_test", "ci", "custom"]
                    },
                    "status": {
                        "type": "string",
                        "enum": ["pass", "fail", "running", "skipped"]
                    },
                    "label": { "type": "string" },
                    "command": { "type": "string" },
                    "exit_code": { "type": "integer" },
                    "summary": { "type": "string" },
                    "log_excerpt": { "type": "string" }
                }
            }
        }),
    ]
}
