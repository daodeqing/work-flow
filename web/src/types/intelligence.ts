import type { ClientSource, ProjectStatus } from './api';

export interface RelayWorkflowBriefSnapshot {
  health_score: number;
  wip_summary: string;
  dominant_client: string | null;
  dominant_model: string | null;
  daily_focus: string[];
  pinned_experiences: string[];
  generated_at: string;
}

export interface ProjectHoverTagDto {
  project_id: string;
  dominant_model: string | null;
  top_skill: string | null;
}

export interface DevPortItemDto {
  port: number;
  pid: number;
  process_name: string;
  url: string;
  command_line: string | null;
  project_id: string | null;
  project_name: string | null;
}

export interface SessionReplyDetectedPayload {
  client: ClientSource;
  project_name: string | null;
  session_title: string;
  session_id: string;
  detected_at: string;
}

// ---------------------------------------------------------------------------
// Habits, Matrix, ROI, Experience Cards & Work Modes
// ---------------------------------------------------------------------------

export interface ClientHabitProfileDto {
  client: ClientSource;
  sessions_window: number;
  sessions_all_time: number;
  share_pct: number;
  trend_delta_pct: number;
  avg_messages_per_session: number;
  top_projects: string[];
  top_models: string[];
}

export interface ProjectModelUsageItemDto {
  model: string;
  sessions: number;
  turns: number;
  token_estimate: number;
  share_pct: number;
}

export interface ProjectModelMatrixRowDto {
  project_id: string;
  project_slug: string;
  project_name: string;
  status: ProjectStatus;
  dominant_client: ClientSource | null;
  dominant_model: string | null;
  total_sessions: number;
  distinct_models: number;
  token_estimate: number;
  models: ProjectModelUsageItemDto[];
}

export interface ModelRoiRowDto {
  model: string;
  provider: string;
  requests: number;
  sessions: number;
  success_rate_pct: number;
  avg_latency_ms: number;
  avg_ttft_ms: number;
  cache_hit_rate_pct: number;
  total_tokens: number;
  estimated_cost_usd: number;
  smooth_tags: number;
  tweaked_tags: number;
  off_track_tags: number;
}

export interface WeekdayHourCellDto {
  weekday: number;
  hour: number;
  sessions: number;
  messages: number;
}

export interface ClientBootTaxDto {
  client: ClientSource;
  instruction_tokens: number;
  skill_description_tokens: number;
  skill_count: number;
  total_boot_tokens: number;
  antigravity_cap_pct: number | null;
}

export interface BurnSpikeSessionDto {
  session_id: string;
  client: ClientSource;
  title: string;
  project_name: string | null;
  primary_model: string | null;
  message_count: number;
  token_estimate: number;
  updated_at: string | null;
  flag: 'high_burn' | 'loop_suspect' | string;
}

export interface WorkflowHealthPillarDto {
  key: string;
  label: string;
  score: number;
  detail: string;
}

export interface WorkflowHealthScoreDto {
  overall: number;
  pillars: WorkflowHealthPillarDto[];
}

export interface HabitExperienceCardDto {
  id: string;
  category: string;
  title: string;
  summary: string;
  evidence: string[];
  suggested_rule_text: string | null;
  source: string;
  pinned: boolean;
  dismissed: boolean;
  created_at: string;
  updated_at: string;
}

export interface UpsertExperienceCardRequest {
  category: string;
  title: string;
  summary: string;
  evidence?: string[];
  suggested_rule_text?: string | null;
  source?: string;
  pinned?: boolean;
}

export interface PatchExperienceCardRequest {
  pinned?: boolean;
  dismissed?: boolean;
}

export interface WorkflowHabitsDto {
  window_days: number;
  generated_at: string;
  total_sessions_analyzed: number;
  dominant_client: ClientSource | null;
  dominant_model: string | null;
  peak_hours: number[];
  late_night_share_pct: number;
  context_switch_avg_projects_per_day: number;
  health_score: WorkflowHealthScoreDto;
  client_profiles: ClientHabitProfileDto[];
  project_model_matrix: ProjectModelMatrixRowDto[];
  model_roi: ModelRoiRowDto[];
  rhythm_heatmap: WeekdayHourCellDto[];
  boot_taxes: ClientBootTaxDto[];
  burn_spikes: BurnSpikeSessionDto[];
  experiences: HabitExperienceCardDto[];
}

// ---------------------------------------------------------------------------
// Skill Intelligence & Reputation
// ---------------------------------------------------------------------------

export interface CommunityIssueDigestDto {
  number: number;
  title: string;
  state: string;
  comments: number;
  thumbs_up: number;
  thumbs_down: number;
  url: string;
  updated_at: string;
}

export interface SimilarSkillRepoDto {
  full_name: string;
  description: string;
  stars: number;
  html_url: string;
  pushed_at: string | null;
}

export interface ExternalReviewSnippetDto {
  source: string;
  url: string;
  title: string;
  excerpt: string;
}

export interface SkillReputationDto {
  source_repo: string | null;
  github_stars: number | null;
  github_forks: number | null;
  github_watchers: number | null;
  github_open_issues: number | null;
  github_archived: boolean;
  github_license: string | null;
  github_pushed_at: string | null;
  github_description: string | null;
  github_topics: string[];
  community_issues: CommunityIssueDigestDto[];
  similar_repos: SimilarSkillRepoDto[];
  external_reviews: ExternalReviewSnippetDto[];
  fetch_status: string;
  fetch_error: string | null;
  fetched_at: string | null;
}

export interface SkillStaticLintDto {
  frontmatter_valid: boolean;
  description_chars: number;
  total_chars: number;
  estimated_tokens: number;
  description_tokens: number;
  exceeds_antigravity_cap: boolean;
  has_progressive_disclosure: boolean;
  cross_client_drift: boolean;
  missing_clients: ClientSource[];
  warnings: string[];
  lint_score: number;
}

export interface SkillUserReviewDto {
  slug: string;
  rating: number | null;
  verdict: string;
  tags: string[];
  notes: string;
  custom_repo_url: string | null;
  custom_review_url: string | null;
  updated_at: string | null;
}

export interface UpsertSkillReviewRequest {
  rating?: number | null;
  verdict?: string;
  tags?: string[];
  notes?: string;
  custom_repo_url?: string | null;
  custom_review_url?: string | null;
}

export interface SkillUsageTelemetryDto {
  mentions_30d: number;
  mentions_all_time: number;
  last_used_at: string | null;
  projects_used: string[];
  clients_used: ClientSource[];
  sparkline_14d: number[];
  trend: 'rising' | 'steady' | 'cooling' | 'unused' | string;
  usage_tier: 'core' | 'active' | 'dormant' | 'unused' | string;
}

export type SkillRoutingMode = 'pinned' | 'routed' | 'disabled';

export interface SkillRoutingPolicyDto {
  slug: string;
  mode: SkillRoutingMode;
  source_path: string;
  detached_count: number;
  updated_at: string;
}

export interface UpdateSkillRoutingRequest {
  mode: SkillRoutingMode;
}

export interface BatchUpdateSkillRoutingRequest {
  slugs: string[];
  mode: SkillRoutingMode;
}

export interface BatchUpdateSkillRoutingResponse {
  updated: SkillRoutingPolicyDto[];
  failed: string[];
}

export interface SkillAuditItemDto {
  slug: string;
  name: string;
  description: string;
  installed_clients: ClientSource[];
  readonly: boolean;
  source_url: string | null;
  source_repo: string | null;
  routing_mode?: SkillRoutingMode;
  grade: 'S' | 'A' | 'B' | 'C' | 'D' | string;
  composite_score: number;
  lint: SkillStaticLintDto;
  usage: SkillUsageTelemetryDto;
  reputation: SkillReputationDto | null;
  user_review: SkillUserReviewDto;
}

export interface SkillOverlapPairDto {
  skill_a: string;
  skill_b: string;
  similarity: number;
  shared_keywords: string[];
}

export interface SkillAuditOverviewDto {
  generated_at: string;
  total_skills: number;
  core_skills: number;
  unused_skills: number;
  total_description_tokens: number;
  routed_skills?: number;
  disabled_skills?: number;
  saved_description_tokens?: number;
  drift_count: number;
  overlap_pairs: SkillOverlapPairDto[];
  skills: SkillAuditItemDto[];
}

export interface RefreshSkillReputationRequest {
  repo_override?: string | null;
  include_web_reviews?: boolean;
  custom_review_url?: string | null;
}

export interface SimulateSkillTriggerRequest {
  prompt: string;
  client?: ClientSource | null;
}

export interface SkillTriggerMatchDto {
  slug: string;
  name: string;
  score: number;
  confidence: 'high' | 'medium' | 'low' | string;
  matched_terms: string[];
  installed_on_client: boolean;
}

export interface SimulateSkillTriggerResponse {
  prompt: string;
  matches: SkillTriggerMatchDto[];
  ambiguity_warning: string | null;
  engine?: string | null;
  fallback_error?: string | null;
}

export interface WfSkillClientStatusDto {
  client_id: string;
  name: string;
  detected: boolean;
  command_installed: boolean;
  mcp_registered: boolean;
  command_paths: string[];
  mcp_config_path?: string | null;
}

export interface WfSkillRouterStatusResponse {
  decisions_configured: boolean;
  decisions_model: string;
  clients: WfSkillClientStatusDto[];
}

export interface SyncWfSkillRouterRequest {
  client_ids?: string[];
  dry_run?: boolean;
  command_path?: string;
}

export interface SyncWfSkillRouterResponse {
  dry_run: boolean;
  backup_id: string;
  synced_clients: string[];
  applied_files: string[];
  status: WfSkillRouterStatusResponse;
}

export interface WfSkillMatchDto {
  slug: string;
  name: string;
  description: string;
  routing_mode: string;
  score: number;
  matched_terms: string[];
  skill_md?: string | null;
  companion_files: string[];
  skill_path: string;
}

export interface WfSkillRouteResponse {
  engine: string;
  reason: string;
  matches: WfSkillMatchDto[];
  fallback_error?: string | null;
}

// ---------------------------------------------------------------------------
// Instruction Parity & Snapshots
// ---------------------------------------------------------------------------

export interface ClientInstructionHealthDto {
  client: ClientSource;
  label: string;
  file_path: string;
  exists: boolean;
  char_count: number;
  byte_count: number;
  line_count: number;
  estimated_tokens: number;
  rule_item_count: number;
  cap_bytes: number | null;
  cap_usage_pct: number | null;
  updated_at: string | null;
  score: number;
  warnings: string[];
}

export interface InstructionDriftRowDto {
  rule_excerpt: string;
  present_in: ClientSource[];
  missing_in: ClientSource[];
}

export interface InstructionFindingDto {
  severity: 'error' | 'warn' | 'info' | string;
  category: string;
  client: ClientSource | null;
  title: string;
  detail: string;
}

export interface ClientMcpParityDto {
  server_name: string;
  present_in: ClientSource[];
  missing_in: ClientSource[];
}

export interface InstructionAuditOverviewDto {
  generated_at: string;
  overall_score: number;
  clients: ClientInstructionHealthDto[];
  drift_rows: InstructionDriftRowDto[];
  findings: InstructionFindingDto[];
  mcp_parity: ClientMcpParityDto[];
}

// ---------------------------------------------------------------------------
// Project Advisor, Worktrees, Portfolio, Friction, Snippets, Retro
// ---------------------------------------------------------------------------

export interface GitWorktreeItemDto {
  path: string;
  branch: string | null;
  head_short: string | null;
  is_main: boolean;
  dirty: boolean;
  changed_files: number;
}

export interface PreShipCheckItemDto {
  key: string;
  label: string;
  passed: boolean;
  detail: string;
}

export interface ProjectStoryEventDto {
  timestamp: string;
  kind: string;
  title: string;
  detail: string | null;
  client: ClientSource | null;
}

export interface ProjectHygieneItemDto {
  project_id: string;
  project_slug: string;
  project_name: string;
  branch: string | null;
  dirty: boolean;
  changed_files: number;
  unpushed_commits: number;
  stash_count: number;
  worktree_count: number;
  silent_progress_sessions: number;
  last_handoff_at: string | null;
  last_session_at: string | null;
}

export interface StalledDecisionCardDto {
  project_id: string;
  project_slug: string;
  project_name: string;
  stale_days: number;
  completion_pct: number;
  dirty_files: number;
  open_prs: number;
  recommended_action: 'finish_sprint' | 'pause_archive' | 'revive' | string;
  rationale: string;
  quick_steps: string[];
}

export interface WipHealthDto {
  total_projects: number;
  in_progress_count: number;
  stalled_count: number;
  completed_count: number;
  near_finish_count: number;
  overload_level: 'healthy' | 'elevated' | 'overloaded' | string;
  recommended_wip_limit: number;
  focus_projects: string[];
}

export interface ProjectAdvisorBriefDto {
  project_id: string;
  project_slug: string;
  project_name: string;
  status: ProjectStatus;
  stale_days: number;
  stalled: boolean;
  local_path: string | null;
  github_repo: string | null;
  dominant_client: ClientSource | null;
  dominant_model: string | null;
  top_models: ProjectModelUsageItemDto[];
  completion_pct: number;
  stage_label: string;
  git_branch: string | null;
  git_dirty: boolean;
  git_changed_files: number;
  unpushed_commits: number;
  stash_count: number;
  worktrees: GitWorktreeItemDto[];
  open_prs_count: number;
  failed_ci_count: number;
  pending_milestones: string[];
  latest_handoff_summary: string | null;
  latest_next_action: string | null;
  silent_progress_alert: boolean;
  linked_ideas_count: number;
  deterministic_next_steps: string[];
  pre_ship_checks: PreShipCheckItemDto[];
  storyline: ProjectStoryEventDto[];
  task_context_pack: string;
}

export interface PortfolioBriefDto {
  generated_at: string;
  wip_health: WipHealthDto;
  daily_focus_items: string[];
  stalled_decisions: StalledDecisionCardDto[];
  hygiene_alerts: ProjectHygieneItemDto[];
  silent_progress_projects: ProjectHygieneItemDto[];
  project_summaries: ProjectAdvisorBriefDto[];
}

export interface FrictionPatternDto {
  id: string;
  category: string;
  pattern_summary: string;
  occurrences: number;
  affected_clients: ClientSource[];
  sample_excerpts: string[];
  draft_rule: string;
}

export interface FrictionReportDto {
  generated_at: string;
  scanned_sessions: number;
  patterns: FrictionPatternDto[];
}

export interface IdeaProjectMatchDto {
  idea_id: string;
  idea_title: string;
  idea_status: string;
  triage_kind: string;
  recommended_project_id: string | null;
  recommended_project_name: string | null;
  match_score: number;
  rationale: string;
  action_hint: string;
}

export interface IdeaRadarResponseDto {
  generated_at: string;
  total_inbox_ideas: number;
  matches: IdeaProjectMatchDto[];
}

export interface SessionSnippetHitDto {
  id: string;
  session_id: string;
  client: ClientSource;
  session_title: string;
  workspace_path: string | null;
  project_name: string | null;
  language: string;
  kind: string;
  content: string;
  timestamp: string | null;
}

export interface SnippetSearchQuery {
  q?: string;
  language?: string;
  kind?: string;
  client?: ClientSource;
  limit?: number;
}

export interface ErrorTriageRequest {
  error_text: string;
  project_id?: string | null;
}

export interface ErrorTriageMatchDto {
  source_type: string;
  title: string;
  project_name: string | null;
  client: ClientSource | null;
  timestamp: string | null;
  excerpt: string;
  session_id: string | null;
}

export interface ErrorTriageResponseDto {
  query_terms: string[];
  local_matches: ErrorTriageMatchDto[];
  sanitized_error_text: string;
  suggested_ai_prompt: string;
}

export interface SecretScanFindingDto {
  file: string;
  line: number;
  rule: string;
  excerpt: string;
}

export interface SecretScanResponseDto {
  project_id: string;
  scanned_files: number;
  passed: boolean;
  findings: SecretScanFindingDto[];
}

export interface SanitizeTextResponse {
  sanitized: string;
  redactions_count: number;
}

export interface TaskRouteRequest {
  task_description: string;
  project_id?: string | null;
  available_models?: string[];
}

export interface TaskRouteRecommendationDto {
  task_category: string;
  recommended_client: ClientSource;
  recommended_model: string;
  fallback_model: string | null;
  recommended_skills: string[];
  rationale: string[];
  opening_prompt: string;
}

export interface WeeklyRetroDto {
  window_days: number;
  range_start: string;
  range_end: string;
  generated_at: string;
  total_sessions: number;
  total_handoffs: number;
  completed_milestones: number;
  merged_prs: number;
  releases_count: number;
  active_projects: string[];
  stalled_projects: string[];
  top_client: ClientSource | null;
  top_model: string | null;
  peak_hours: number[];
  next_week_focus: string[];
  markdown_export: string;
}

// ---------------------------------------------------------------------------
// Work Modes, Config Snapshots, Session Feedback Tags & Native Resume
// ---------------------------------------------------------------------------

export interface WorkModeProfileDto {
  id: string;
  name: string;
  icon: string;
  project_slugs: string[];
  preferred_backend_id: string | null;
  preferred_model_id: string | null;
  pinned_skills: string[];
  pinned_prompt_ids: string[];
  is_active: boolean;
  created_at: string;
  updated_at: string;
}

export interface UpsertWorkModeRequest {
  id?: string | null;
  name: string;
  icon?: string;
  project_slugs?: string[];
  preferred_backend_id?: string | null;
  preferred_model_id?: string | null;
  pinned_skills?: string[];
  pinned_prompt_ids?: string[];
  is_active?: boolean;
}

export interface ConfigSnapshotDto {
  id: string;
  label: string;
  note: string;
  snapshot_dir: string;
  clients: ClientSource[];
  skills_count: number;
  created_at: string;
}

export interface ConfigSnapshotDiffItemDto {
  client: ClientSource;
  file_name: string;
  changed: boolean;
  snapshot_content: string;
  current_content: string;
}

export interface ConfigSnapshotDiffDto {
  snapshot: ConfigSnapshotDto;
  items: ConfigSnapshotDiffItemDto[];
}

export interface SessionFeedbackTagDto {
  session_id: string;
  outcome: 'smooth' | 'tweaked' | 'off_track' | string;
  task_category: string;
  note: string;
  updated_at: string;
}

export interface UpsertSessionFeedbackRequest {
  outcome: string;
  task_category?: string;
  note?: string;
}

export interface SessionResumeItemDto {
  id: string;
  client: ClientSource;
  external_session_id: string;
  title: string;
  workspace_path: string | null;
  primary_model: string | null;
  git_branch: string | null;
  message_count: number;
  updated_at: string | null;
  resume_command: string | null;
  feedback: SessionFeedbackTagDto | null;
}

export interface SessionResumeGroupDto {
  project_key: string;
  project_name: string;
  git_branch: string | null;
  sessions: SessionResumeItemDto[];
}

// ---------------------------------------------------------------------------
// Read-Only AI Advisor Context, Reports & Conversations
// ---------------------------------------------------------------------------

export type AdvisorScenario =
  | 'global'
  | 'habits'
  | 'skill_audit'
  | 'instructions_audit'
  | 'project_brief'
  | 'task_routing'
  | 'weekly_retro'
  | 'friction_distill'
  | 'error_triage';

export type AdvisorBudgetMode = 'compact' | 'standard' | 'deep';

export type AdvisorIncludeSection =
  | 'projects'
  | 'sessions'
  | 'habits'
  | 'skills'
  | 'instructions'
  | 'experiences';

export interface BuildAdvisorContextRequest {
  scenario: AdvisorScenario | string;
  target_id?: string | null;
  budget_mode?: AdvisorBudgetMode | string;
  extra_query?: string | null;
  project_ids?: string[];
  include_sections?: string[];
}

export interface EvidenceCapsuleDto {
  kind: string;
  label: string;
  detail: string;
}

export interface AdvisorReportDto {
  id: string;
  report_kind: string;
  target_id: string | null;
  title: string;
  backend_label: string;
  model_id: string;
  prompt_fingerprint: string;
  estimated_input_tokens: number;
  content_markdown: string;
  structured_json: string;
  pinned: boolean;
  created_at: string;
}

export interface CreateAdvisorReportRequest {
  report_kind: string;
  target_id?: string | null;
  title: string;
  backend_label: string;
  model_id: string;
  prompt_fingerprint?: string;
  estimated_input_tokens?: number;
  content_markdown: string;
  structured_json?: string;
  pinned?: boolean;
}

export interface AdvisorContextBundleDto {
  scenario: string;
  target_id: string | null;
  budget_mode: string;
  prompt_fingerprint: string;
  estimated_input_tokens: number;
  system_prompt: string;
  context_markdown: string;
  evidence_capsules: EvidenceCapsuleDto[];
  cached_report: AdvisorReportDto | null;
  project_scope_paths?: string[];
  included_projects_count?: number;
}

export interface AdvisorConversationDto {
  id: string;
  title: string;
  context_kind: string;
  context_target_id: string | null;
  backend_id: string | null;
  model_id: string | null;
  created_at: string;
  updated_at: string;
  message_count: number;
}

export interface AdvisorMessageDto {
  id: string;
  conversation_id: string;
  role: 'user' | 'assistant' | 'system' | string;
  content: string;
  metadata_json: string;
  created_at: string;
}

export interface CreateAdvisorConversationRequest {
  title: string;
  context_kind?: string;
  context_target_id?: string | null;
  backend_id?: string | null;
  model_id?: string | null;
}

export interface AppendAdvisorMessageRequest {
  role: string;
  content: string;
  metadata_json?: string;
}

// ---------------------------------------------------------------------------
// Desktop Tauri Advisor Client Backends (read-only ECPA / ACP / local files)
// ---------------------------------------------------------------------------

export interface AdvisorBackendDto {
  id: string;
  sourceKind:
    | 'agent_cli'
    | 'custom_client'
    | 'ecpa_kernel'
    | 'ecpa_oauth'
    | 'acp_account'
    | 'local_file'
    | string;
  label: string;
  detail: string;
  protocol: string;
  models: string[];
  available: boolean;
  removable: boolean;
  note: string | null;
  mode?: 'cli' | 'api' | string;
  cliKind?: string | null;
  cliPath?: string | null;
  supportsReasoning?: boolean;
  reasoningLevels?: string[];
}

export interface AdvisorTestResultDto {
  ok: boolean;
  latencyMs: number;
  message: string;
}

export interface AdvisorChatMessageInput {
  role: string;
  content: string;
}

export interface AdvisorStreamRequest {
  backendId: string;
  modelId: string;
  systemPrompt: string;
  messages: AdvisorChatMessageInput[];
  maxTokens?: number;
  reasoningEffort?: string | null;
  cwd?: string | null;
  scopePaths?: string[];
}

export interface AdvisorStreamEventPayload {
  streamId: string;
  kind: 'delta' | 'reasoning' | 'tool' | 'done' | 'error' | string;
  text: string;
}

export interface AdvisorMessageMetadata {
  reasoning?: string;
  tools?: string[];
  mode?: 'cli' | 'api' | string;
  backendId?: string;
  backendLabel?: string;
  modelId?: string;
  reasoningEffort?: string;
  elapsedSec?: number;
  isLocal?: boolean;
}

export type GuardrailClient = 'antigravity' | 'codex' | 'claude' | 't3';

export interface GuardrailTemplateDto {
  client: string;
  file_name: string;
  markdown: string;
}

export type RuleResolverClient =
  | 'codex'
  | 'claude'
  | 'antigravity'
  | 'cursor'
  | 'windsurf'
  | 'cline'
  | 'augment';

export interface ResolveEffectiveRulesRequest {
  client: RuleResolverClient | string;
  project_id?: string | null;
  workspace_path?: string | null;
  sub_path?: string | null;
}

export interface EffectiveRuleSourceDto {
  source_path: string;
  rel_path: string;
  scope: string;
  line_start: number;
  line_end: number;
  byte_size: number;
  matched: boolean;
  match_reason: string;
  always_apply?: boolean | null;
  globs: string[];
  trigger?: string | null;
  duplicate_of?: string | null;
  legacy: boolean;
  preview: string;
}

export interface EffectiveRuleConflictDto {
  kind: string;
  message: string;
  paths: string[];
}

export interface ResolveEffectiveRulesResponse {
  client: string;
  workspace_path: string | null;
  active_sub_path: string;
  detected_subdirs: string[];
  load_status: 'confirmed_loaded' | 'simulated_match' | string;
  load_status_detail: string;
  verified_session_id?: string | null;
  matched_count: number;
  rules: EffectiveRuleSourceDto[];
  conflicts: EffectiveRuleConflictDto[];
}

export interface McpInventoryItemDto {
  id: string;
  name: string;
  client: string;
  scope: 'global' | 'workspace' | string;
  transport: 'stdio' | 'http' | 'sse' | string;
  command?: string | null;
  args: string[];
  url?: string | null;
  env_keys: string[];
  config_path: string;
  project_id?: string | null;
}

export interface McpInventoryResponse {
  project_id: string | null;
  servers: McpInventoryItemDto[];
}

export interface McpProbeRequest {
  server_id: string;
  project_id?: string | null;
  confirm_workspace_exec?: boolean;
}

export interface McpToolInfoDto {
  name: string;
  description?: string | null;
}

export interface McpProbeResultDto {
  ok: boolean;
  latency_ms: number;
  server_name: string | null;
  server_version: string | null;
  protocol_version: string | null;
  tools: McpToolInfoDto[];
  error?: string | null;
  requires_confirmation: boolean;
}
