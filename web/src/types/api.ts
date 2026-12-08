export type ProjectStatus =
  | 'incubating'
  | 'in_progress'
  | 'paused'
  | 'completed'
  | 'archived';

export type IdeaStatus = 'inbox' | 'incubated' | 'archived';

export type ClientSource =
  | 'antigravity'
  | 'codex'
  | 'cindy'
  | 't3'
  | 'claude'
  | 'manual';

export type PrimaryClient = 'antigravity' | 'codex' | 'claude' | 't3';

export type DriftStatus =
  | 'in_sync'
  | 'drifted'
  | 'missing_target'
  | 'corrupted_marker'
  | 'size_exceeded';

export type McpTargetClient =
  | 'antigravity'
  | 'codex'
  | 'cindy'
  | 'cindy_global'
  | 'claude';

export type KnowledgeSourceFile = 'memory' | 'decisions';
export type PromotionTargetKind = 'global_rule' | 'skill';

export interface HealthResponse {
  status: string;
  version: string;
  uptime_sec: number;
  rss_bytes: number;
}

export interface IdeaDto {
  id: string;
  title: string;
  body: string;
  tags: string[];
  project_hint: string | null;
  project_id?: string | null;
  project_name?: string | null;
  source: string;
  source_device: string | null;
  remote_seq: number | null;
  status: IdeaStatus;
  incubated_project_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface CreateIdeaRequest {
  title?: string;
  body?: string;
  content?: string;
  tags?: string[];
  project_hint?: string;
  project_id?: string | null;
  auto_match_project?: boolean;
  source?: string;
  source_device?: string;
}

export interface UpdateIdeaRequest {
  title?: string;
  body?: string;
  content?: string;
  tags?: string[];
  project_hint?: string;
  project_id?: string | null;
  auto_match_project?: boolean;
  status?: IdeaStatus;
}

export interface QuickCommand {
  label: string;
  command: string;
}

export interface HandoffContextDto {
  branch?: string | null;
  last_test_command?: string | null;
  last_test_result?: string | null;
  changed_files?: string[];
  session_id?: string | null;
  client?: string | null;
  sub_path?: string | null;
}

export interface ProjectLatestSessionDto {
  client: ClientSource;
  external_session_id: string;
  title?: string | null;
  git_branch?: string | null;
  updated_at?: string | null;
  can_direct_resume: boolean;
  resume_command?: string | null;
  cd_resume_command?: string | null;
}

export interface ProjectDto {
  id: string;
  slug: string;
  name: string;
  description: string | null;
  status: ProjectStatus;
  next_action: string | null;
  local_path: string | null;
  quick_commands: QuickCommand[];
  stalled: boolean;
  stale_days: number;
  last_activity_at: string;
  latest_handoff_summary: string | null;
  latest_client_source: ClientSource | null;
  client_label?: string | null;
  github_repo?: string | null;
  handoff_count?: number;
  session_count?: number;
  client_sources?: ClientSource[];
  recent_activity_7d?: number[];
  recent_activity_dates_7d?: string[];
  recent_activity_14d?: number[];
  recent_activity_dates_14d?: string[];
  latest_session?: ProjectLatestSessionDto | null;
  open_milestones_count?: number;
  created_at: string;
  updated_at: string;
}

export interface ProjectSummaryRef {
  id: string;
  slug: string;
  name: string;
  status: ProjectStatus;
  local_path: string | null;
  next_action: string | null;
  stalled: boolean;
}

export interface CreateProjectRequest {
  name: string;
  slug?: string;
  description?: string;
  status?: ProjectStatus;
  next_action?: string;
  local_path?: string;
  quick_commands?: QuickCommand[];
}

export interface UpdateProjectRequest {
  name?: string;
  description?: string;
  status?: ProjectStatus;
  status_note?: string;
  next_action?: string | null;
  local_path?: string | null;
  github_repo?: string | null;
  quick_commands?: QuickCommand[];
}

export interface DiscoveredProjectDto {
  name: string;
  root_path: string;
  canonical_path: string;
  sources: ClientSource[];
  session_count: number;
  recent_titles: string[];
  last_active_at: string | null;
  exists_on_disk: boolean;
  already_tracked: boolean;
  tracked_project_id: string | null;
  suggested_status: ProjectStatus;
  recent_activity_7d: number[];
  recent_activity_dates_7d?: string[];
}

export interface ClientScanSummaryDto {
  client: ClientSource;
  available: boolean;
  discovered_count: number;
}

export interface ProjectDiscoveryResult {
  projects: DiscoveredProjectDto[];
  total_discovered: number;
  new_count: number;
  already_tracked_count: number;
  scanned_clients: ClientScanSummaryDto[];
  scanned_at: string;
}

export interface ImportProjectItem {
  root_path: string;
  name?: string;
  status?: ProjectStatus;
  description?: string;
  next_action?: string;
}

export interface ImportProjectsRequest {
  import_all_new?: boolean;
  default_status?: ProjectStatus;
  items?: ImportProjectItem[];
}

export interface ImportProjectErrorDto {
  root_path: string;
  reason: string;
}

export interface ImportProjectsResult {
  imported: ProjectDto[];
  skipped_existing: number;
  failed: ImportProjectErrorDto[];
}

export interface IncubateIdeaRequest {
  name?: string;
  slug?: string;
  description?: string;
  initial_status?: ProjectStatus;
  next_action?: string;
  local_path?: string;
  quick_commands?: QuickCommand[];
}

export interface IncubateIdeaResponse {
  idea: IdeaDto;
  project: ProjectDto;
}

export interface HandoffDto {
  id: string;
  project_id: string;
  client_source: ClientSource;
  client_label?: string | null;
  summary_lines: string[];
  decision: string | null;
  next_action: string | null;
  created_at: string;
  context?: HandoffContextDto | null;
}

export interface HandoffUpdateInput {
  project_slug_or_path: string;
  summary_lines: string[];
  next_action?: string;
  client_source: ClientSource | string;
  decision?: string;
  context?: HandoffContextDto;
}

export interface HandoffUpdateOutput {
  handoff_id: string;
  status_updated: boolean;
  synced_targets: string[];
  capsule: string;
}

export interface DailyActivityPoint {
  date: string;
  handoffs: number;
  git_snapshots: number;
  status_changes: number;
  total: number;
}

export interface ClientActivityCount {
  client_source: ClientSource;
  handoffs: number;
  sessions: number;
  total: number;
}

export interface StatusCount {
  status: ProjectStatus;
  count: number;
}

export interface ProjectAnalyticsDto {
  project_id: string;
  slug: string;
  window_days: number;
  total_handoffs: number;
  total_snapshots: number;
  total_status_changes: number;
  stale_days: number;
  stalled: boolean;
  activity_series: DailyActivityPoint[];
  client_distribution: ClientActivityCount[];
}

export interface DailyClientChatPoint {
  date: string;
  antigravity: number;
  codex: number;
  claude: number;
  t3: number;
  total: number;
}

export interface DynamicClientActivityDto {
  client_id: string;
  display_name: string;
  sessions: number;
  handoffs: number;
  total: number;
  project_count: number;
  detected: boolean;
  is_custom: boolean;
  color_hint: string;
}

export interface GlobalAnalyticsDto {
  window_days: number;
  total_projects: number;
  stalled_projects: number;
  total_ideas: number;
  inbox_ideas: number;
  total_handoffs: number;
  projects_by_status: StatusCount[];
  activity_over_time: DailyActivityPoint[];
  client_activity: ClientActivityCount[];
  client_activity_14d?: ClientActivityCount[];
  daily_client_chats?: DailyClientChatPoint[];
  dynamic_client_activity_14d?: DynamicClientActivityDto[];
}

export interface HandoffCapsuleDto {
  project_id: string;
  slug: string;
  capsule_text: string;
  line_count: number;
  char_count: number;
  est_tokens: number;
  generated_at: string;
}

export interface StatusTransitionDto {
  id: string;
  from_status: ProjectStatus | null;
  to_status: ProjectStatus;
  note: string | null;
  created_at: string;
}

export interface GitFileChange {
  path: string;
  status: string;
  insertions: number | null;
  deletions: number | null;
}

export interface GitStatusDto {
  is_git_repo: boolean;
  branch: string | null;
  head_sha: string | null;
  dirty: boolean;
  changed_files: number;
  staged: number;
  unstaged: number;
  untracked: number;
  summary: string;
  files: GitFileChange[];
}

export interface GitSnapshotDto {
  id: string;
  project_id: string;
  branch: string | null;
  head_sha: string | null;
  dirty: boolean;
  changed_files: number;
  insertions: number;
  deletions: number;
  summary: string;
  wip_ref: string | null;
  created_at: string;
}

export interface GitWipResponse {
  wip_ref: string;
  snapshot: GitSnapshotDto;
}

export interface GitWipRollbackResponse {
  restored_ref: string;
  status: GitStatusDto;
}

export interface OutputReviewCardDto {
  project: ProjectSummaryRef;
  stale_days: number;
  window_days: number;
  recent_handoffs: HandoffDto[];
  status_transitions: StatusTransitionDto[];
  git_snapshots: GitSnapshotDto[];
  highlights: string[];
  generated_at: string;
}

export interface ExportChangelogResponse {
  path: string;
  markdown: string;
  entries_count: number;
}

export interface OpenDirResponse {
  local_path: string;
  opened: boolean;
}

export interface FileBudgetDto {
  name: string;
  chars: number;
  est_tokens: number;
  stale_days: number;
  exists: boolean;
}

export interface ContextHealthDto {
  project_id: string;
  total_chars: number;
  est_tokens: number;
  stale_days: number;
  needs_slimming: boolean;
  files: FileBudgetDto[];
}

export interface SlimContextResponse {
  dry_run: boolean;
  archived_entries: number;
  archive_files: string[];
  before_chars: number;
  after_chars: number;
  before_tokens: number;
  after_tokens: number;
}

export interface PromoteKnowledgeRequest {
  source_file: KnowledgeSourceFile;
  entry_text: string;
  target_kind: PromotionTargetKind;
  skill_name?: string;
  title?: string;
  trigger_sync?: boolean;
}

export interface PromoteKnowledgeResponse {
  target_path: string;
  promoted_title: string;
  synced_targets: string[];
  sync_recommended: boolean;
  deduplicated: boolean;
}

export interface SkillSummaryDto {
  name: string;
  description: string;
  source_client: ClientSource | null;
  ssot_path: string;
  canonical_origin: string | null;
  imported_at: string;
}

export interface DiscoveredSkillDto {
  name: string;
  description: string;
  source_client: ClientSource;
  path: string;
  canonical_path: string;
  already_in_ssot: boolean;
  is_junction: boolean;
}

export interface DiscoverSkillsResponse {
  skills: DiscoveredSkillDto[];
}

export interface ImportSkillsResponse {
  imported: SkillSummaryDto[];
  skipped: number;
}

export type SkillScopeKind = 'user' | 'shared_agents' | 'builtin' | 'plugin' | 'ssot';

export interface SkillLocationDto {
  client: ClientSource;
  path: string;
  readonly: boolean;
  scope?: SkillScopeKind | string;
}

export interface ManagedSkillItemDto {
  slug: string;
  name: string;
  description: string;
  installed_clients: ClientSource[];
  shared_agents_dir: boolean;
  readonly: boolean;
  subfiles: string[];
  locations: SkillLocationDto[];
  installed_at?: string | null;
  updated_at: string | null;
  source_url?: string | null;
  source_repo?: string | null;
}

export interface SkillWorkbenchResponse {
  skills: ManagedSkillItemDto[];
  client_counts: Record<string, number>;
}

export interface SkillSubfileDetailDto {
  rel_path: string;
  size_bytes: number;
  content?: string | null;
}

export interface SkillDetailDto {
  slug: string;
  name: string;
  description: string;
  body_markdown: string;
  raw_skill_md: string;
  frontmatter_valid: boolean;
  subfiles: SkillSubfileDetailDto[];
  installed_clients: ClientSource[];
  locations: SkillLocationDto[];
  shared_agents_dir: boolean;
  readonly: boolean;
  selected_client: ClientSource | null;
  installed_at?: string | null;
  updated_at?: string | null;
  source_url?: string | null;
  source_repo?: string | null;
}

export type ManagedSkillDetailDto = SkillDetailDto;

export interface ExtraSkillFileInput {
  rel_path: string;
  content: string;
}

export interface UpsertSkillRequest {
  slug: string;
  name: string;
  description: string;
  body_markdown: string;
  target_clients: ClientSource[];
  extra_files?: ExtraSkillFileInput[];
}

export interface SyncSkillRequest {
  source_client?: ClientSource;
  target_clients: ClientSource[];
}

export interface SkillMutationResponse {
  slug: string;
  skill: ManagedSkillItemDto | null;
  affected_clients: ClientSource[];
  written_paths: string[];
  removed_paths: string[];
  backup_path: string | null;
}

export interface BatchDeleteSkillItem {
  slug: string;
  clients?: ClientSource[];
  all?: boolean;
}

export interface BatchDeleteSkillsRequest {
  items: BatchDeleteSkillItem[];
}

export interface BatchDeleteSkillFailure {
  slug: string;
  error: string;
}

export interface BatchDeleteSkillsResponse {
  deleted: string[];
  skipped_readonly: string[];
  failed: BatchDeleteSkillFailure[];
  backup_paths: string[];
}

export interface ClientInstructionDto {
  client: ClientSource;
  label: string;
  file_path: string;
  exists: boolean;
  raw_content: string;
  user_content: string;
  managed_content: string | null;
  char_count: number;
  line_count: number;
  updated_at: string | null;
}

export interface ExtraClientInstructionDto {
  client: string;
  label: string;
  file_path: string;
  exists: boolean;
  raw_content: string;
  user_content: string;
  managed_content: string | null;
  char_count: number;
  line_count: number;
  updated_at: string | null;
}

export interface InstructionsOverviewResponse {
  clients: ClientInstructionDto[];
  extra_clients?: ExtraClientInstructionDto[];
  shared_prompts: PromptPresetDto[];
}

export interface UpdateClientInstructionRequest {
  content: string;
  mode?: 'full' | 'user_preserve_managed';
}

export interface SyncInstructionsRequest {
  source_client?: ClientSource;
  source_extra_client?: string;
  content?: string;
  target_clients: ClientSource[];
  extra_target_clients?: string[];
  strategy?: 'replace_user_section' | 'append' | 'overwrite_full';
}

export interface SyncInstructionsResponse {
  updated: ClientInstructionDto[];
  extra_updated?: ExtraClientInstructionDto[];
  backup_paths: string[];
}

export interface ProjectAgentFileDto {
  project_id: string;
  project_name: string;
  project_slug: string;
  relative_path: string;
  file_path: string;
  file_name: string;
  kind: 'agents' | 'claude' | 'gemini' | string;
  exists: boolean;
  content: string;
  char_count: number;
  line_count: number;
  byte_count: number;
  estimated_tokens: number;
  warnings: string[];
  updated_at: string | null;
}

export interface ProjectAgentGroupDto {
  project_id: string;
  project_name: string;
  project_slug: string;
  local_path: string | null;
  github_repo: string | null;
  exists_on_disk: boolean;
  files: ProjectAgentFileDto[];
}

export interface ProjectAgentsOverviewResponse {
  projects: ProjectAgentGroupDto[];
  total_files: number;
  total_tokens: number;
}

export interface UpdateProjectAgentFileRequest {
  project_id: string;
  relative_path: string;
  content: string;
}

export interface DeleteProjectAgentFileRequest {
  project_id: string;
  relative_path: string;
}

export interface DeleteProjectAgentFileResponse {
  project_id: string;
  relative_path: string;
  deleted_path: string;
  backup_path: string | null;
}

export interface GlobalRulesDto {
  content: string;
  updated_at: string | null;
}

export interface PromptPresetDto {
  id: string;
  name: string;
  category: string;
  content: string;
  enabled: boolean;
  target_clients: ClientSource[];
  created_at: string;
  updated_at: string;
}

export interface CreatePromptPresetRequest {
  name: string;
  category?: string;
  content: string;
  enabled?: boolean;
  target_clients?: ClientSource[];
}

export interface UpdatePromptPresetRequest {
  name?: string;
  category?: string;
  content?: string;
  enabled?: boolean;
  target_clients?: ClientSource[];
}

export interface SyncTargetPreviewDto {
  target_id: string;
  client: ClientSource;
  target_path: string;
  drift_status: DriftStatus;
  unified_diff: string;
  byte_size: number;
  exceeds_limit: boolean;
}

export interface SyncPreviewResponse {
  targets: SyncTargetPreviewDto[];
}

export interface SyncApplyResponse {
  backup_id: string;
  applied_targets: string[];
}

export interface SyncRollbackResponse {
  restored_files: string[];
}

export interface McpActionResponse {
  backup_id: string;
  modified_files: string[];
}

export interface IndexSessionsResponse {
  indexed_files: number;
  indexed_messages: number;
  skipped_unchanged: number;
}

export interface SessionHitDto {
  id: string;
  client_source: ClientSource;
  session_id: string;
  external_session_id?: string | null;
  title: string;
  project_path: string | null;
  timestamp: string | null;
  source_path: string;
  snippet: string;
}

export interface SessionSearchResponse {
  hits: SessionHitDto[];
  total: number;
  needs_reindex?: boolean;
}

export interface SessionInjectedInstructionDto {
  kind: string;
  content: string;
}

export interface SessionMessageDto {
  index: number;
  role: string;
  content: string;
  timestamp?: string | null;
}

export interface SessionDetailDto {
  id: string;
  client: ClientSource;
  external_session_id: string;
  title: string;
  workspace_path: string | null;
  source_path: string;
  session_updated_at: string | null;
  message_count: number;
  injected_instructions: SessionInjectedInstructionDto[];
  messages: SessionMessageDto[];
  source_available?: boolean;
}

export interface ExportSessionsZipRequest {
  ids: string[];
}

export interface AppSettingsDto {
  port: number;
  stale_days: number;
  relay_url: string | null;
  relay_token_configured: boolean;
  t3_export_dir: string | null;
  github_oauth_client_id?: string | null;
  decisions_api_url?: string | null;
  decisions_model?: string | null;
  decisions_api_key_configured?: boolean;
  decisions_api_key_masked?: string | null;
  decisions_daily_limit?: number | null;
}

export interface UpdateSettingsRequest {
  stale_days?: number;
  relay_url?: string;
  t3_export_dir?: string;
  github_oauth_client_id?: string;
  decisions_api_url?: string;
  decisions_model?: string;
  decisions_api_key?: string;
  decisions_daily_limit?: number;
}

export interface TestDecisionsRequest {
  api_url?: string;
  model?: string;
  api_key?: string;
}

export interface TestDecisionsResponse {
  ok: boolean;
  endpoint: string;
  model: string;
  latency_ms: number;
  noul_score: number | null;
  prompt_tokens?: number | null;
  total_tokens?: number | null;
  upstream_limit?: number | null;
  upstream_remaining?: number | null;
  upstream_reset?: string | null;
  error: string | null;
}

export interface DecisionsFeatureUsageDto {
  feature: string;
  requests: number;
  success_requests: number;
  tokens: number;
}

export interface DecisionsUsageSummaryDto {
  key_configured: boolean;
  key_fingerprint: string;
  daily_limit: number | null;
  today_requests: number;
  estimated_remaining_today: number | null;
  last_7d_requests: number;
  last_30d_requests: number;
  total_requests: number;
  today_tokens: number;
  total_tokens: number;
  today_rate_limited: number;
  last_call_at?: string | null;
  last_status_code?: number | null;
  upstream_limit?: number | null;
  upstream_remaining?: number | null;
  upstream_reset?: string | null;
  by_feature: DecisionsFeatureUsageDto[];
}

export interface ClientDiagnosticWarningDto {
  clientId: string;
  clientName: string;
  code: string;
  severity: 'error' | 'warn' | 'info' | string;
  title: string;
  detail: string;
  inspectedPaths: string[];
  dismissed: boolean;
  suggestedAction: string;
}

export interface ClientDiagnosticAdapterDto {
  clientId: string;
  name: string;
  isPrimary: boolean;
  isCustom: boolean;
  hasOverride: boolean;
  detected: boolean;
  supportsLocalSessions: boolean;
  scannedSessions: number;
  colorHint: string;
  ruleFilePath: string | null;
  skillsDir: string | null;
  sessionsDir: string | null;
  mcpConfigPath: string | null;
  cliCommand: string | null;
  inspectedPaths: string[];
  pathExists: boolean;
}

export interface ClientDiagnosticsOverviewDto {
  clients: ClientDiagnosticAdapterDto[];
  warnings: ClientDiagnosticWarningDto[];
  activeWarningCount: number;
  dismissedWarningCount: number;
}

export interface SkillSearchItemDto {
  id: string;
  name: string;
  owner_repo: string;
  description: string;
  stars: number;
  url: string;
  install_source: string;
  curated: boolean;
}

export interface SkillSearchResponseDto {
  query: string;
  items: SkillSearchItemDto[];
  from_cache_or_curated: boolean;
}

export interface SkillInstallCandidateDto {
  slug: string;
  name: string;
  description: string;
  rel_dir: string;
  file_count: number;
  total_bytes: number;
  content_sha256: string;
  file_paths: string[];
  skill_md_preview: string;
}

export interface PreviewSkillInstallResponse {
  source_type: string;
  source_label: string;
  source_repo: string | null;
  source_url: string | null;
  recommended_slug: string | null;
  skills: SkillInstallCandidateDto[];
}

export interface ExecuteSkillInstallRequest {
  source: string;
  skill_slug?: string;
  expected_content_sha256: string;
  target_clients: string[];
  target_project_ids: string[];
}

export interface InstallSkillBundleResponse {
  slug: string;
  scope: 'global' | 'project' | string;
  target_clients: string[];
  target_project_ids: string[];
  written_paths: string[];
  backup_path: string | null;
}

export interface WatcherStatusDto {
  enabled: boolean;
  paused: boolean;
  state: 'watching' | 'syncing' | 'paused' | 'disabled' | 'error' | string;
  watched_dirs: string[];
  last_sync_at: string | null;
  last_sync_duration_ms: number | null;
  last_indexed_files: number;
  unimported_projects_count: number;
  total_syncs: number;
  last_error: string | null;
}

export interface RelaySyncResultDto {
  pulled_ideas: number;
  pulled_notes: number;
  pushed_projects: number;
  latest_seq: number;
  synced_at: string;
}

export interface RelayProjectSnapshot {
  id: string;
  slug: string;
  name: string;
  status: ProjectStatus;
  next_action: string | null;
  stalled: boolean;
  stale_days: number;
  latest_handoff_summary: string | null;
  updated_at: string;
}

export interface RelayIdeaDto {
  id: string;
  seq: number;
  title: string;
  body: string;
  tags: string[];
  source_device: string | null;
  status: IdeaStatus;
  created_at: string;
}

export type * from './intelligence';
export type * from './remoteServers';
export type * from './workflows';
import type { RelayWorkflowBriefSnapshot } from './intelligence';

export interface MobileOverviewResponse {
  projects: RelayProjectSnapshot[];
  global_metrics: GlobalAnalyticsDto;
  recent_ideas: RelayIdeaDto[];
  workflow_brief?: RelayWorkflowBriefSnapshot | null;
}

export interface WebhookIdeaRequest {
  title: string;
  body?: string;
  tags?: string[];
  source_device?: string;
}

export interface WebhookIdeaResponse {
  id: string;
  seq: number;
  created_at: string;
}

export interface EasyCliProxySourceDto {
  available: boolean;
  db_events_count: number;
  agent_usage_available: boolean;
  live_8317_online: boolean;
  live_queue_len?: number | null;
  live_auth_count?: number | null;
}

export interface CockpitToolsSourceDto {
  available: boolean;
  token_cache_entries: number;
  quota_observations_count: number;
}

export interface UsageSourcesDto {
  easy_cli_proxy: EasyCliProxySourceDto;
  cockpit_tools: CockpitToolsSourceDto;
}

export interface UsageTotalsDto {
  total_requests: number;
  failed_requests: number;
  canceled_requests: number;
  total_tokens: number;
  input_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  cache_read_tokens: number;
  cache_creation_tokens: number;
  estimated_cost_usd: number;
}

export interface UsageDailyPointDto {
  day: string;
  requests: number;
  input_tokens: number;
  output_tokens: number;
  cache_tokens: number;
  total_tokens: number;
}

export interface UsageProviderBreakdownDto {
  provider: string;
  requests: number;
  total_tokens: number;
  input_tokens: number;
  output_tokens: number;
}

export interface UsageModelBreakdownDto {
  model: string;
  provider: string;
  requests: number;
  total_tokens: number;
  input_tokens: number;
  output_tokens: number;
  estimated_cost_usd: number;
}

export interface UsageQuotaObservationDto {
  platform: string;
  metric: string;
  label: string;
  remaining: number;
  reset_at_ms?: number | null;
  observed_at_ms: number;
}

export interface UsageSummaryDto {
  sources: UsageSourcesDto;
  totals: UsageTotalsDto;
  daily: UsageDailyPointDto[];
  by_provider: UsageProviderBreakdownDto[];
  by_model: UsageModelBreakdownDto[];
  quotas: UsageQuotaObservationDto[];
}

export type MilestoneStatus = 'todo' | 'in_progress' | 'done';

export interface ProjectMilestoneDto {
  id: string;
  project_id: string;
  title: string;
  description: string | null;
  status: MilestoneStatus;
  sort_order: number;
  completed_at: string | null;
  created_at: string;
  updated_at: string;
}

export type AchievementKind =
  | 'pr_open'
  | 'pr_merged'
  | 'release'
  | 'milestone_done'
  | 'feature_commit'
  | 'handoff';

export interface AchievementItemDto {
  id: string;
  kind: AchievementKind;
  title: string;
  badge: string | null;
  scope: string | null;
  url: string | null;
  additions: number | null;
  deletions: number | null;
  timestamp: string;
  source: string;
}

export interface ChecklistProgressDto {
  file_name: string;
  done: number;
  total: number;
  recent_done: string[];
}

export interface GitProgressMetaDto {
  is_git_repo: boolean;
  branch: string | null;
  head_short: string | null;
  github_repo: string | null;
  latest_tag: string | null;
  merged_pr_count: number;
  commits_14d: number;
  total_commits: number;
  gh_status: string;
}

export interface ProgressFactorDto {
  label: string;
  weight: number;
  earned: number;
  detail: string;
}

export interface GitHubAccountStatusDto {
  connected: boolean;
  username: string | null;
  token_masked: string | null;
  cached_repos_count: number;
  repos_fetched_at: string | null;
}

export interface GitHubAuthOptionsDto {
  oauth_client_id_configured: boolean;
  oauth_client_id_preview: string | null;
  gh_cli_available: boolean;
  gh_cli_logged_in: boolean;
  gh_cli_username: string | null;
  browser_login_available: boolean;
  preferred_mode: 'device_flow' | 'gh_cli_web' | 'pat_only' | string;
}

export interface StartGitHubOAuthRequest {
  client_id?: string;
  open_browser?: boolean;
}

export interface GitHubOAuthFlowStatusDto {
  flow_id: string;
  mode: 'device_flow' | 'gh_cli_web' | string;
  status: 'pending' | 'completed' | 'failed' | 'expired' | 'cancelled' | string;
  user_code: string | null;
  verification_uri: string;
  browser_opened: boolean;
  expires_at: string | null;
  interval_sec: number;
  account: GitHubAccountStatusDto | null;
  matched_count: number | null;
  error: string | null;
}

export interface GitHubRepoItemDto {
  full_name: string;
  name: string;
  owner: string;
  html_url: string;
  description: string | null;
  default_branch: string;
  private: boolean;
  stargazers_count: number;
  forks_count: number;
  open_issues_count: number;
  language: string | null;
  pushed_at: string | null;
}

export interface GitHubLabelDto {
  name: string;
  color: string | null;
}

export interface GitHubPrSummaryDto {
  number: number;
  title: string;
  state: string;
  draft: boolean;
  merged: boolean;
  merged_at: string | null;
  html_url: string;
  user_login: string | null;
  head_ref: string | null;
  base_ref: string | null;
  labels: GitHubLabelDto[];
  created_at: string;
  updated_at: string;
}

export interface GitHubPrFileDto {
  filename: string;
  status: string;
  additions: number;
  deletions: number;
}

export interface GitHubPrDetailDto {
  number: number;
  title: string;
  state: string;
  draft: boolean;
  merged: boolean;
  merged_at: string | null;
  html_url: string;
  user_login: string | null;
  head_ref: string | null;
  base_ref: string | null;
  body: string | null;
  additions: number;
  deletions: number;
  changed_files: number;
  commits: number;
  mergeable_state: string | null;
  review_state: string;
  labels: GitHubLabelDto[];
  files: GitHubPrFileDto[];
  created_at: string;
  updated_at: string;
}

export interface GitHubIssueSummaryDto {
  number: number;
  title: string;
  state: string;
  html_url: string;
  user_login: string | null;
  labels: GitHubLabelDto[];
  created_at: string;
  updated_at: string;
}

export interface GitHubCiRunDto {
  id: number;
  name: string;
  status: string;
  conclusion: string | null;
  head_branch: string | null;
  head_sha?: string | null;
  html_url: string;
  created_at: string;
}

export type VerificationKind =
  | 'build'
  | 'test'
  | 'lint'
  | 'host_test'
  | 'ci'
  | 'custom';

export type VerificationStatus = 'pass' | 'fail' | 'running' | 'skipped';

export interface CommitVerificationDto {
  id: string;
  project_id: string;
  commit_sha: string;
  commit_short: string;
  branch: string | null;
  check_kind: VerificationKind;
  status: VerificationStatus;
  label: string;
  command: string | null;
  exit_code: number | null;
  summary: string | null;
  log_excerpt: string | null;
  source: string;
  external_url: string | null;
  created_at: string;
}

export interface CommitVerificationGroupDto {
  commit_sha: string;
  commit_short: string;
  branch: string | null;
  is_current_head: boolean;
  is_stale_sha: boolean;
  overall_status: VerificationStatus;
  latest_at: string;
  checks: CommitVerificationDto[];
}

export interface ProjectVerificationsResponse {
  project_id: string;
  current_head_sha: string | null;
  current_branch: string | null;
  groups: CommitVerificationGroupDto[];
}

export interface RecordVerificationRequest {
  commit_sha?: string;
  branch?: string;
  check_kind: VerificationKind;
  status: VerificationStatus;
  label?: string;
  command?: string;
  exit_code?: number;
  summary?: string;
  log_excerpt?: string;
  source?: string;
  external_url?: string;
}

export interface GitHubReleaseDto {
  tag_name: string;
  name: string | null;
  html_url: string;
  published_at: string | null;
  prerelease: boolean;
}

export interface GitHubMilestoneDto {
  number: number;
  title: string;
  state: string;
  open_issues: number;
  closed_issues: number;
  due_on: string | null;
  html_url: string | null;
}

export interface GitHubRepoSnapshotDto {
  repo: GitHubRepoItemDto;
  branches_count: number;
  prs: GitHubPrSummaryDto[];
  open_prs_count: number;
  merged_prs_count: number;
  issues: GitHubIssueSummaryDto[];
  open_issues_count: number;
  closed_issues_count: number;
  milestones: GitHubMilestoneDto[];
  ci_runs: GitHubCiRunDto[];
  releases: GitHubReleaseDto[];
  fetched_at: string;
}

export interface GitHubAutoMatchItemDto {
  project_id: string;
  project_name: string;
  github_repo: string;
  reason: string;
}

export interface GitHubAutoMatchResponse {
  matched: GitHubAutoMatchItemDto[];
  already_linked: number;
  unmatched: number;
  total_repos: number;
}

export interface ImportGitHubRepoItem {
  full_name: string;
  name?: string | null;
  status?: ProjectStatus;
  description?: string | null;
}

export interface ImportGitHubReposRequest {
  items: ImportGitHubRepoItem[];
}

export interface ImportGitHubRepoErrorDto {
  full_name: string;
  message: string;
}

export interface ImportGitHubReposResponse {
  imported: ProjectDto[];
  skipped: string[];
  errors: ImportGitHubRepoErrorDto[];
}

export interface ProjectProgressSummaryDto {
  project_id: string;
  source: string;
  rule_label?: string;
  completed: number | null;
  total: number | null;
  percent: number | null;
  stage_label: string;
  milestones_done: number;
  milestones_total: number;
  checklist: ChecklistProgressDto | null;
  git: GitProgressMetaDto;
  latest_achievement: AchievementItemDto | null;
  progress_breakdown?: ProgressFactorDto[];
  github_repo?: string | null;
  open_prs_count?: number;
  open_issues_count?: number;
  github_stars?: number | null;
  ci_conclusion?: string | null;
}

export interface ProjectProgressDetailDto {
  project: ProjectSummaryRef;
  summary: ProjectProgressSummaryDto;
  milestones: ProjectMilestoneDto[];
  achievements: AchievementItemDto[];
  github_snapshot?: GitHubRepoSnapshotDto | null;
  generated_at: string;
}

export interface GlobalAchievementItemDto {
  project_id: string;
  project_name: string;
  project_slug: string;
  project_status: ProjectStatus;
  item: AchievementItemDto;
}

export interface ShippedPulseStatsDto {
  open_prs_count?: number;
  open_issues_count?: number;
  merged_prs_14d: number;
  releases_14d: number;
  milestones_done_14d: number;
  feature_commits_14d: number;
  tracked_with_progress: number;
}

export interface GlobalShippedPulseDto {
  window_days: number;
  stats: ShippedPulseStatsDto;
  open_prs?: GlobalAchievementItemDto[];
  recent_achievements: GlobalAchievementItemDto[];
  project_summaries: Record<string, ProjectProgressSummaryDto>;
  generated_at: string;
}

export interface SkillBackupItemDto {
  backup_id: string;
  slug: string;
  operation: string;
  created_at: string;
  clients: ClientSource[];
  has_manifest: boolean;
}

export interface SkillBackupDiffResponse {
  backup_id: string;
  slug: string;
  client: ClientSource;
  unified_diff: string;
  changed_files: string[];
}

export interface RestoreSkillBackupRequest {
  backup_id: string;
  client?: ClientSource | null;
}

export interface RestoreSkillBackupResponse {
  slug: string;
  backup_id: string;
  restored_clients: ClientSource[];
  restored_paths: string[];
  pre_restore_backup_path: string | null;
}
