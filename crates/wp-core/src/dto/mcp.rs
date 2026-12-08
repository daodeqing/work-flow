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

// --- Slim Domain MCP Tools (v2: 4 unified entrypoints) ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfSkillInput {
    pub task: String,
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub include_pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfSkillMatch {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub routing_mode: String,
    pub score: f64,
    #[serde(default)]
    pub matched_terms: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_md: Option<String>,
    #[serde(default)]
    pub companion_files: Vec<String>,
    pub skill_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfSkillOutput {
    pub engine: String,
    pub reason: String,
    #[serde(default)]
    pub matches: Vec<WfSkillMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfContextInput {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(
        default,
        alias = "project_slug_or_path",
        alias = "project_path",
        alias = "project_id"
    )]
    pub project: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub memory_scope: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfContextOutput {
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_context: Option<GetProjectContextOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<SearchMemoryOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_brief: Option<GetWorkflowBriefOutput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfRecordInput {
    pub kind: String,
    #[serde(
        default,
        alias = "project_slug_or_path",
        alias = "project_path",
        alias = "project_id"
    )]
    pub project: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, alias = "body", alias = "text")]
    pub content: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default, alias = "client_source")]
    pub client: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub summary_lines: Option<Vec<String>>,
    #[serde(default)]
    pub next_action: Option<String>,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub check_kind: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub log_excerpt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfWorkflowInput {
    pub action: String,
    #[serde(default)]
    pub workflow_id: Option<String>,
    #[serde(
        default,
        alias = "project_slug_or_path",
        alias = "project_path",
        alias = "project_id"
    )]
    pub project: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub subagent_id: Option<String>,
    #[serde(default)]
    pub subagent_name: Option<String>,
    #[serde(default)]
    pub task_prompt: Option<String>,
    #[serde(default, alias = "workspace_path")]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub timeout_sec: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WfWorkflowRouteOutput {
    pub engine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended_client: Option<String>,
    pub reason: String,
    pub next_step: String,
}

pub fn mcp_tools_schema() -> Vec<Value> {
    vec![
        json!({
            "name": "wf_skill",
            "description": "Find and load on-demand or pinned skills for the current task. Returns full SKILL.md body (Top 2) and companion file paths.",
            "inputSchema": {
                "type": "object",
                "required": ["task"],
                "properties": {
                    "task": { "type": "string", "minLength": 1, "description": "Task description, intent, or skill keyword/slug." },
                    "client": { "type": "string", "description": "Optional client filter (claude_code, codex, gemini_cli, antigravity, opencode, cursor)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 5, "default": 2 },
                    "include_pinned": { "type": "boolean", "default": true }
                }
            }
        }),
        json!({
            "name": "wf_context",
            "description": "Retrieve project STATUS/handoffs, search cross-client memory/sessions/decisions/ideas, or fetch the project workflow brief.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search query across memory, decisions, sessions, and ideas." },
                    "project": { "type": "string", "description": "Project ID, slug, name, or workspace path." },
                    "scope": {
                        "type": "string",
                        "enum": ["auto", "project", "memory", "workflow"],
                        "default": "auto"
                    },
                    "memory_scope": {
                        "type": "string",
                        "enum": ["all", "memory", "decisions", "sessions", "ideas"],
                        "default": "all"
                    },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 10 }
                }
            }
        }),
        json!({
            "name": "wf_record",
            "description": "Record an idea/inspiration, cross-client handoff summary, or build/test verification evidence.",
            "inputSchema": {
                "type": "object",
                "required": ["kind"],
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["idea", "handoff", "verification"]
                    },
                    "project": { "type": "string", "description": "Project ID, slug, name, or workspace path (ideas auto-match if omitted)." },
                    "title": { "type": "string", "description": "Idea title (required for kind=idea unless derived from content)." },
                    "content": { "type": "string", "description": "Idea details/notes." },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "client": { "type": "string", "description": "Client identifier for handoff (e.g. antigravity, codex, claude, t3)." },
                    "summary": { "type": "string", "description": "Handoff or verification summary text." },
                    "summary_lines": { "type": "array", "items": { "type": "string" }, "description": "3-5 concise handoff lines." },
                    "next_action": { "type": "string" },
                    "decision": { "type": "string" },
                    "branch": { "type": "string" },
                    "commit_sha": { "type": "string" },
                    "check_kind": { "type": "string", "enum": ["build", "test", "lint", "host_test", "ci", "custom"] },
                    "status": { "type": "string", "enum": ["pass", "fail", "running", "skipped"] },
                    "label": { "type": "string" },
                    "command": { "type": "string" },
                    "exit_code": { "type": "integer" },
                    "log_excerpt": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "wf_workflow",
            "description": "Route a task to the best workflow template/client, list or inspect workflows, verify client readiness, or dispatch a workflow subagent.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["route", "list", "get", "verify", "dispatch"]
                    },
                    "workflow_id": { "type": "string" },
                    "project": { "type": "string", "description": "Project ID, slug, name, or workspace path." },
                    "task": { "type": "string", "description": "Task description used for action=route or fallback task_prompt for action=dispatch." },
                    "client": { "type": "string" },
                    "subagent_id": { "type": "string" },
                    "subagent_name": { "type": "string" },
                    "task_prompt": { "type": "string" },
                    "working_dir": { "type": "string" },
                    "mode": { "type": "string", "enum": ["auto", "api", "cli"] },
                    "timeout_sec": { "type": "integer", "minimum": 5, "maximum": 300 }
                }
            }
        }),
    ]
}
