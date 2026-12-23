// ---------------------------------------------------------------------------
// Multi-Workflow REST DTOs (snake_case — matches crates/wp-core/src/dto/workflows.rs)
// ---------------------------------------------------------------------------

export interface WorkflowPlannerConfig {
  client_id: string;
  model_id: string;
  reasoning_effort: string;
  custom_params: string;
  responsibility: string;
}

export interface WorkflowSubagentConfig {
  id: string;
  sort_order: number;
  name: string;
  responsibility: string;
  is_readonly: boolean;
  client_id: string;
  model_id: string;
  reasoning_effort: string;
  custom_params: string;
}

export interface WorkflowSubagentInput {
  id?: string;
  sort_order?: number;
  name: string;
  responsibility?: string;
  is_readonly?: boolean;
  client_id: string;
  model_id?: string;
  reasoning_effort?: string;
  custom_params?: string;
}

export interface WorkflowConfig {
  id: string;
  name: string;
  description: string;
  is_builtin: boolean;
  command_slug?: string;
  planner: WorkflowPlannerConfig;
  subagents: WorkflowSubagentConfig[];
  execution_rules: string;
  bound_project_ids: string[];
  synced_clients: string[];
  created_at: string;
  updated_at: string;
}

export interface CreateWorkflowRequest {
  name: string;
  description?: string;
  planner: WorkflowPlannerConfig;
  subagents?: WorkflowSubagentInput[];
  execution_rules?: string;
  bound_project_ids?: string[];
}

export interface UpdateWorkflowRequest {
  name?: string;
  description?: string;
  planner?: WorkflowPlannerConfig;
  subagents?: WorkflowSubagentInput[];
  execution_rules?: string;
}

export interface CloneWorkflowRequest {
  name?: string;
}

export interface SetWorkflowProjectsRequest {
  project_ids: string[];
}

export interface SyncWorkflowRequest {
  client_ids: string[];
  dry_run?: boolean;
  register_mcp?: boolean;
  command_path?: string;
}

export interface SyncWorkflowClientResultDto {
  client_id: string;
  rule_target_paths: string[];
  native_agent_paths?: string[];
  slash_commands?: string[];
  mcp_target_path?: string;
  mcp_status?:
    | 'preview'
    | 'applied'
    | 'updated'
    | 'unchanged'
    | 'not_configured'
    | 'skipped'
    | string;
  status:
    | 'size_exceeded'
    | 'preview'
    | 'dry_run'
    | 'applied'
    | 'unchanged'
    | 'skipped'
    | string;
  unified_diffs: string[];
  byte_sizes: number[];
  exceeds_limit: boolean;
}

export interface SyncWorkflowResponse {
  workflow_id: string;
  dry_run: boolean;
  backup_id: string;
  applied_files: string[];
  clients: SyncWorkflowClientResultDto[];
  synced_clients: string[];
}

export interface WorkflowSyncRollbackResponse {
  restored_files: string[];
}

export interface GenerateWorkflowLaunchPromptRequest {
  project_id: string;
  client_id?: string;
}

export interface WorkflowLaunchPromptResponse {
  workflow_id: string;
  workflow_name: string;
  project_id: string;
  project_slug: string;
  project_name: string;
  project_local_path?: string;
  client_id?: string;
  prompt: string;
}

export interface CustomModelEntry {
  id: string;
  client_id: string | null;
  model_id: string;
  display_name: string;
  reasoning_effort: string | null;
  params_json: string;
  created_at: string;
  updated_at: string;
}

export interface UpsertCustomModelRequest {
  client_id?: string | null;
  model_id: string;
  display_name?: string;
  reasoning_effort?: string | null;
  params_json?: string;
}

export type CustomClientRuleFormat = 'markdown_managed' | 'dedicated_file' | string;
export type CustomClientMcpFormat = 'json_mcp_servers' | 'toml_mcp_servers' | string;

export interface CustomClientEntry {
  id: string;
  name: string;
  description: string;
  cli_command: string;
  launch_args_template: string;
  rule_file_path: string;
  rule_format: CustomClientRuleFormat;
  mcp_config_path: string | null;
  mcp_config_format: CustomClientMcpFormat | null;
  skills_dir?: string;
  sessions_dir?: string;
  override_builtin_id?: string | null;
  created_at: string;
  updated_at: string;
}

export interface UpsertCustomClientRequest {
  id?: string;
  name: string;
  description?: string;
  cli_command?: string;
  launch_args_template?: string;
  rule_file_path?: string;
  rule_format?: CustomClientRuleFormat;
  mcp_config_path?: string;
  mcp_config_format?: CustomClientMcpFormat;
  skills_dir?: string;
  sessions_dir?: string;
  override_builtin_id?: string;
}

// ---------------------------------------------------------------------------
// SSE Events (snake_case)
// ---------------------------------------------------------------------------

export interface WorkflowUpdatedEventData {
  workflow_id: string;
  action: string;
}

export interface RegistryUpdatedEventData {
  kind: 'models' | 'clients' | string;
}

export interface WorkflowSyncCompletedEventData {
  synced_targets: string[];
  drift_count: number;
}

// ---------------------------------------------------------------------------
// Desktop Tauri IPC DTOs (camelCase — matches crates/wp-desktop/src/workflow_clients.rs)
// ---------------------------------------------------------------------------

export interface WorkflowDiscoveredModelDto {
  id: string;
  displayName: string;
  provider: string;
  providerInstanceId?: string | null;
  sourceLabel: string;
  supportedEfforts: string[];
}

export interface WorkflowDiscoveredClientDto {
  clientId: string;
  name: string;
  kind: 'ide_and_cli' | 'cli' | 'web_export' | 'custom' | 'extended' | 'api_provider' | 'local_file' | string;
  installed: boolean;
  detected: boolean;
  binaryPath: string | null;
  configPath: string | null;
  discoveredModels: string[];
  modelDetails?: WorkflowDiscoveredModelDto[];
  runtimeSources?: string[];
  capabilities: string[];
  ruleSyncSupported: boolean;
  mcpSyncSupported: boolean;
  removable: boolean;
  note: string | null;
  skillsDir?: string | null;
  sessionsDir?: string | null;
  overrideBuiltinId?: string | null;
  isCustom?: boolean;
  supportsLocalSessions?: boolean;
  pathExists?: boolean;
}

export interface WorkflowVerifyCheckDto {
  key: string;
  label: string;
  ok: boolean;
  detail: string;
}

export interface WorkflowVerifyResponse {
  ok: boolean;
  workflow_id: string;
  client_id: string;
  client_detected: boolean;
  runtime_sources: string[];
  checks: WorkflowVerifyCheckDto[];
}

export interface DispatchWorkflowSubagentRequest {
  subagent_id?: string;
  subagent_name?: string;
  task_prompt: string;
  working_dir?: string;
  mode?: string;
  timeout_sec?: number;
}

export interface DispatchWorkflowSubagentResponse {
  ok: boolean;
  workflow_id: string;
  subagent_id: string;
  subagent_name: string;
  runner: string;
  client_id: string;
  model_id: string;
  is_readonly: boolean;
  exit_code?: number | null;
  output: string;
  duration_ms: number;
}

export interface ClearAllWorkflowsResponse {
  deleted_workflows: number;
  modified_files: string[];
  removed_files: string[];
  backup_id: string;
}

export interface CodexRegisteredAgentRoleDto {
  name: string;
  description: string;
  config_file: string;
  model: string;
  reasoning_effort: string;
  sandbox_mode: string;
  managed_by_workflow: boolean;
  file_exists: boolean;
}

export interface CodexSubagentSettingsDto {
  config_path: string;
  config_exists: boolean;
  enabled: boolean;
  max_concurrent_threads_per_session: number;
  default_subagent_model: string;
  default_subagent_reasoning_effort: string;
  interrupt_message: boolean;
  registered_roles: CodexRegisteredAgentRoleDto[];
}

export interface UpdateCodexSubagentSettingsRequest {
  enabled?: boolean;
  max_concurrent_threads_per_session?: number;
  default_subagent_model?: string;
  default_subagent_reasoning_effort?: string;
  interrupt_message?: boolean;
}

export interface WorkflowLaunchClientRequest {
  clientId: string;
  projectId?: string | null;
  projectPath?: string | null;
  workflowId?: string | null;
  promptText?: string | null;
  customCliCommand?: string | null;
}

export interface WorkflowLaunchClientResultDto {
  launched: boolean;
  clientId: string;
  method:
    | 'cli_terminal'
    | 'ide_window'
    | 'gui_folder'
    | 'desktop_app'
    | 'prompt_only_fallback'
    | 'not_installed_fallback'
    | string;
  workingDir: string;
  promptText: string;
  note: string | null;
}
