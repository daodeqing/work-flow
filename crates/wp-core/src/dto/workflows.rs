use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WorkflowPlannerConfig {
    pub client_id: String,
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub custom_params: String,
    #[serde(default)]
    pub responsibility: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowSubagentConfig {
    pub id: String,
    pub sort_order: i32,
    pub name: String,
    #[serde(default)]
    pub responsibility: String,
    #[serde(default)]
    pub is_readonly: bool,
    pub client_id: String,
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub custom_params: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub command_slug: String,
    #[serde(default)]
    pub description: String,
    pub is_builtin: bool,
    pub planner: WorkflowPlannerConfig,
    #[serde(default)]
    pub subagents: Vec<WorkflowSubagentConfig>,
    #[serde(default)]
    pub execution_rules: String,
    #[serde(default)]
    pub bound_project_ids: Vec<String>,
    #[serde(default)]
    pub synced_clients: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowSubagentInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub sort_order: Option<i32>,
    pub name: String,
    #[serde(default)]
    pub responsibility: String,
    #[serde(default)]
    pub is_readonly: bool,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub custom_params: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateWorkflowRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub planner: WorkflowPlannerConfig,
    #[serde(default)]
    pub subagents: Vec<WorkflowSubagentInput>,
    #[serde(default)]
    pub execution_rules: String,
    #[serde(default)]
    pub bound_project_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateWorkflowRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub planner: Option<WorkflowPlannerConfig>,
    #[serde(default)]
    pub subagents: Option<Vec<WorkflowSubagentInput>>,
    #[serde(default)]
    pub execution_rules: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloneWorkflowRequest {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SetWorkflowProjectsRequest {
    #[serde(default)]
    pub project_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncWorkflowRequest {
    #[serde(default)]
    pub client_ids: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub register_mcp: Option<bool>,
    #[serde(default)]
    pub command_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWorkflowClientResultDto {
    pub client_id: String,
    pub rule_target_paths: Vec<String>,
    #[serde(default)]
    pub native_agent_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_target_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_status: Option<String>,
    pub status: String,
    #[serde(default)]
    pub unified_diffs: Vec<String>,
    #[serde(default)]
    pub byte_sizes: Vec<usize>,
    #[serde(default)]
    pub exceeds_limit: bool,
    #[serde(default)]
    pub slash_commands: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWorkflowResponse {
    pub workflow_id: String,
    pub dry_run: bool,
    #[serde(default)]
    pub backup_id: String,
    #[serde(default)]
    pub applied_files: Vec<String>,
    #[serde(default)]
    pub clients: Vec<SyncWorkflowClientResultDto>,
    #[serde(default)]
    pub synced_clients: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerateWorkflowLaunchPromptRequest {
    pub project_id: String,
    #[serde(default)]
    pub client_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowLaunchPromptResponse {
    pub workflow_id: String,
    pub workflow_name: String,
    pub project_id: String,
    pub project_slug: String,
    pub project_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomModelEntry {
    pub id: String,
    #[serde(default)]
    pub client_id: Option<String>,
    pub model_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub params_json: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertCustomModelRequest {
    #[serde(default)]
    pub client_id: Option<String>,
    pub model_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub params_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomClientEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cli_command: String,
    #[serde(default)]
    pub launch_args_template: String,
    #[serde(default)]
    pub rule_file_path: String,
    pub rule_format: String,
    #[serde(default)]
    pub mcp_config_path: Option<String>,
    #[serde(default)]
    pub mcp_config_format: Option<String>,
    #[serde(default)]
    pub skills_dir: String,
    #[serde(default)]
    pub sessions_dir: String,
    #[serde(default)]
    pub override_builtin_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpsertCustomClientRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cli_command: Option<String>,
    #[serde(default)]
    pub launch_args_template: Option<String>,
    #[serde(default)]
    pub rule_file_path: Option<String>,
    #[serde(default)]
    pub rule_format: Option<String>,
    #[serde(default)]
    pub mcp_config_path: Option<String>,
    #[serde(default)]
    pub mcp_config_format: Option<String>,
    #[serde(default)]
    pub skills_dir: Option<String>,
    #[serde(default)]
    pub sessions_dir: Option<String>,
    #[serde(default)]
    pub override_builtin_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDiscoveredModelDto {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<String>,
    #[serde(default)]
    pub source_label: String,
    #[serde(default)]
    pub supported_efforts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDiscoveredClientDto {
    pub client_id: String,
    pub name: String,
    pub kind: String,
    pub installed: bool,
    pub detected: bool,
    pub binary_path: Option<String>,
    pub config_path: Option<String>,
    pub discovered_models: Vec<String>,
    #[serde(default)]
    pub model_details: Vec<WorkflowDiscoveredModelDto>,
    #[serde(default)]
    pub runtime_sources: Vec<String>,
    pub capabilities: Vec<String>,
    pub rule_sync_supported: bool,
    pub mcp_sync_supported: bool,
    pub removable: bool,
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_builtin_id: Option<String>,
    #[serde(default)]
    pub is_custom: bool,
    #[serde(default = "default_true_bool")]
    pub supports_local_sessions: bool,
    #[serde(default)]
    pub path_exists: bool,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowVerifyCheckDto {
    pub key: String,
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowVerifyResponse {
    pub ok: bool,
    pub workflow_id: String,
    pub client_id: String,
    pub client_detected: bool,
    #[serde(default)]
    pub runtime_sources: Vec<String>,
    #[serde(default)]
    pub checks: Vec<WorkflowVerifyCheckDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DispatchWorkflowSubagentRequest {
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DispatchWorkflowSubagentResponse {
    pub ok: bool,
    pub workflow_id: String,
    pub subagent_id: String,
    pub subagent_name: String,
    pub runner: String,
    pub client_id: String,
    pub model_id: String,
    pub is_readonly: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub output: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClearAllWorkflowsResponse {
    pub deleted_workflows: usize,
    #[serde(default)]
    pub modified_files: Vec<String>,
    #[serde(default)]
    pub removed_files: Vec<String>,
    #[serde(default)]
    pub backup_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexRegisteredAgentRoleDto {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub config_file: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub sandbox_mode: String,
    #[serde(default)]
    pub managed_by_workflow: bool,
    #[serde(default)]
    pub file_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSubagentSettingsDto {
    pub config_path: String,
    pub config_exists: bool,
    pub enabled: bool,
    pub max_concurrent_threads_per_session: usize,
    #[serde(default)]
    pub default_subagent_model: String,
    #[serde(default)]
    pub default_subagent_reasoning_effort: String,
    pub interrupt_message: bool,
    #[serde(default)]
    pub registered_roles: Vec<CodexRegisteredAgentRoleDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateCodexSubagentSettingsRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub max_concurrent_threads_per_session: Option<usize>,
    #[serde(default)]
    pub default_subagent_model: Option<String>,
    #[serde(default)]
    pub default_subagent_reasoning_effort: Option<String>,
    #[serde(default)]
    pub interrupt_message: Option<bool>,
}
