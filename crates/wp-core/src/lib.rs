pub mod dto;
pub mod error;

#[cfg(feature = "full")]
pub mod analytics;
#[cfg(feature = "full")]
pub mod capsule;
#[cfg(feature = "full")]
pub mod client_registry;
#[cfg(feature = "full")]
pub mod config;
#[cfg(feature = "full")]
pub mod context;
#[cfg(feature = "full")]
pub mod db;
#[cfg(feature = "full")]
pub mod decisions_usage;
#[cfg(feature = "full")]
pub mod friction;
#[cfg(feature = "full")]
pub mod git;
#[cfg(feature = "full")]
pub mod github;
#[cfg(feature = "full")]
pub mod habits;
#[cfg(feature = "full")]
pub mod handoffs;
#[cfg(feature = "full")]
pub mod ideas;
#[cfg(feature = "full")]
pub mod instruction_audit;
#[cfg(feature = "full")]
pub mod instructions;
#[cfg(feature = "full")]
pub mod knowledge;
#[cfg(feature = "full")]
pub mod mcp_inventory;
#[cfg(feature = "full")]
pub mod progress;
#[cfg(feature = "full")]
pub mod project_advisor;
#[cfg(feature = "full")]
pub mod project_discovery;
#[cfg(feature = "full")]
pub mod projects;
#[cfg(feature = "full")]
pub mod prompts;
#[cfg(feature = "full")]
pub mod relay_sync;
#[cfg(feature = "full")]
pub mod retro;
#[cfg(feature = "full")]
pub mod review;
#[cfg(feature = "full")]
pub mod rule_resolver;
#[cfg(feature = "full")]
pub mod search;
#[cfg(feature = "full")]
pub mod sessions;
#[cfg(feature = "full")]
pub mod skill_intel;
#[cfg(feature = "full")]
pub mod skill_routing;
#[cfg(feature = "full")]
pub mod skill_workbench;
#[cfg(feature = "full")]
pub mod skills;
#[cfg(feature = "full")]
pub mod sync;
#[cfg(feature = "full")]
pub mod usage;
#[cfg(feature = "full")]
pub mod verifications;
#[cfg(feature = "full")]
pub mod workflows;
#[cfg(feature = "full")]
pub mod workspace;

pub use error::{ErrorKind, WpError, WpResult};

#[cfg(feature = "full")]
mod core_facade {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, MutexGuard};

    use rusqlite::Connection;

    use crate::config::{AppConfig, ClientRootsConfig, RelayRuntimeOverrides, ResolvedClientRoots};
    use crate::dto::analytics::{
        EnrichedGlobalAnalyticsDto, GlobalAnalyticsDto, ProjectAnalyticsDto,
    };
    use crate::dto::common::ClientSource;
    use crate::dto::context::{
        ContextHealthDto, PromoteKnowledgeRequest, PromoteKnowledgeResponse, PromotionTargetKind,
        SlimContextRequest, SlimContextResponse,
    };
    use crate::dto::git::{
        CreateWipRequest, GitSnapshotDto, GitStatusDto, GitWipResponse, GitWipRollbackResponse,
        RollbackWipRequest,
    };
    use crate::dto::github::{
        GitHubAccountStatusDto, GitHubAutoMatchResponse, GitHubRepoItemDto, GitHubRepoSnapshotDto,
        ImportGitHubReposRequest, ImportGitHubReposResponse,
    };
    use crate::dto::ideas::{
        CreateIdeaRequest, IdeaDto, IncubateIdeaRequest, IncubateIdeaResponse, ListIdeasQuery,
        UpdateIdeaRequest,
    };
    use crate::dto::mcp::{
        CaptureIdeaInput, CaptureIdeaOutput, GetProjectContextInput, GetProjectContextOutput,
        HandoffUpdateInput, HandoffUpdateOutput, SearchMemoryInput, SearchMemoryOutput,
        WfContextInput, WfContextOutput, WfRecordInput, WfSkillInput, WfSkillMatch, WfSkillOutput,
        WfWorkflowInput, WfWorkflowRouteOutput,
    };
    use crate::dto::progress::{
        ApplyMilestoneTemplateRequest, CreateMilestoneRequest, GlobalShippedPulseDto,
        ProjectMilestoneDto, ProjectProgressDetailDto, UpdateMilestoneRequest,
    };
    use crate::dto::projects::{
        CreateProjectRequest, DiscoverProjectsQuery, HandoffDto, ImportProjectsRequest,
        ImportProjectsResult, ListProjectsQuery, ProjectDiscoveryResult, ProjectDto,
        UpdateProjectRequest,
    };
    use crate::dto::relay::{
        AppSettingsDto, DecisionsCallRecordInput, DecisionsUsageSummaryDto, RelayIdeaDto,
        RelaySyncRequest, RelaySyncResponse, RelaySyncResultDto, UpdateSettingsRequest,
    };
    use crate::dto::review::{
        ExportChangelogRequest, ExportChangelogResponse, HandoffCapsuleDto, OutputReviewCardDto,
    };
    use crate::dto::sessions::{
        IndexSessionsRequest, IndexSessionsResponse, SessionDetailDto, SessionExportOutcome,
        SessionSearchQuery, SessionSearchResponse,
    };
    use crate::dto::sync::{
        CreatePromptPresetRequest, DiscoverSkillsRequest, DiscoverSkillsResponse, GlobalRulesDto,
        ImportSkillsRequest, ImportSkillsResponse, McpActionResponse, McpRegisterRequest,
        PromptPresetDto, SkillSummaryDto, SyncApplyRequest, SyncApplyResponse, SyncPreviewRequest,
        SyncPreviewResponse, SyncRollbackRequest, SyncRollbackResponse, UpdateGlobalRulesRequest,
        UpdatePromptPresetRequest,
    };
    use crate::dto::usage::UsageSummaryDto;
    use crate::dto::workbench::{
        BatchDeleteSkillsRequest, BatchDeleteSkillsResponse, ClientInstructionDto,
        DeleteProjectAgentFileRequest, DeleteProjectAgentFileResponse, DeleteWorkbenchSkillQuery,
        InstallSkillBundleRequest, InstallSkillBundleResponse, InstructionsOverviewResponse,
        ManagedSkillDetailDto, ProjectAgentFileDto, ProjectAgentsOverviewResponse,
        SkillWorkbenchDetailQuery, SkillWorkbenchListQuery, SkillWorkbenchListResponse,
        SkillWorkbenchMutationResponse, SyncInstructionsRequest, SyncInstructionsResponse,
        SyncWorkbenchSkillRequest, UpdateClientInstructionRequest, UpdateProjectAgentFileRequest,
        UpsertWorkbenchSkillRequest,
    };
    use crate::error::{WpError, WpResult};
    use crate::handoffs::HandoffSyncAdapter;
    use crate::sessions::SessionSourceRoots;
    use crate::sync::ManagedBlockHandoffSyncAdapter;

    pub struct WpCore {
        data_root: PathBuf,
        conn: Mutex<Connection>,
        config: Mutex<AppConfig>,
        runtime_client_roots: Option<ClientRootsConfig>,
        runtime_relay_overrides: RelayRuntimeOverrides,
        sync_adapter: Arc<dyn HandoffSyncAdapter>,
    }

    impl WpCore {
        pub fn open(data_root: impl AsRef<Path>) -> WpResult<Self> {
            let root = data_root.as_ref().to_path_buf();
            crate::workspace::init_data_root(&root)?;
            let cfg = AppConfig::load_or_create(&root)?;
            let conn = crate::db::open_connection(&root.join("hub.db"))?;
            let adapter = Arc::new(ManagedBlockHandoffSyncAdapter::new(root.clone()));
            Ok(Self {
                data_root: root,
                conn: Mutex::new(conn),
                config: Mutex::new(cfg),
                runtime_client_roots: None,
                runtime_relay_overrides: RelayRuntimeOverrides::default(),
                sync_adapter: adapter,
            })
        }

        pub fn open_with_config(data_root: impl AsRef<Path>, config: AppConfig) -> WpResult<Self> {
            config.validate()?;
            let root = data_root.as_ref().to_path_buf();
            crate::workspace::init_data_root(&root)?;
            config.save(&root)?;
            let conn = crate::db::open_connection(&root.join("hub.db"))?;
            let adapter = Arc::new(ManagedBlockHandoffSyncAdapter::new(root.clone()));
            Ok(Self {
                data_root: root,
                conn: Mutex::new(conn),
                config: Mutex::new(config),
                runtime_client_roots: None,
                runtime_relay_overrides: RelayRuntimeOverrides::default(),
                sync_adapter: adapter,
            })
        }

        pub fn open_with_roots(
            data_root: impl AsRef<Path>,
            roots: ClientRootsConfig,
        ) -> WpResult<Self> {
            let root = data_root.as_ref().to_path_buf();
            crate::workspace::init_data_root(&root)?;
            let cfg = AppConfig::load_or_create(&root)?;
            let conn = crate::db::open_connection(&root.join("hub.db"))?;
            let adapter = Arc::new(ManagedBlockHandoffSyncAdapter::new(root.clone()));
            Ok(Self {
                data_root: root,
                conn: Mutex::new(conn),
                config: Mutex::new(cfg),
                runtime_client_roots: Some(roots),
                runtime_relay_overrides: RelayRuntimeOverrides::default(),
                sync_adapter: adapter,
            })
        }

        pub fn open_from_env(data_root: impl AsRef<Path>) -> WpResult<Self> {
            let relay_overrides = RelayRuntimeOverrides::from_env_overrides();
            let core = if let Some(roots) = ClientRootsConfig::from_env_overrides() {
                Self::open_with_roots(data_root, roots)?
            } else {
                Self::open(data_root)?
            };
            Ok(core.with_relay_overrides(relay_overrides))
        }

        pub fn with_relay_overrides(mut self, overrides: RelayRuntimeOverrides) -> Self {
            self.runtime_relay_overrides = overrides;
            self
        }

        pub fn with_sync_adapter(mut self, adapter: Arc<dyn HandoffSyncAdapter>) -> Self {
            self.sync_adapter = adapter;
            self
        }

        pub fn data_root(&self) -> &Path {
            &self.data_root
        }

        pub fn runtime_client_roots(&self) -> Option<&ClientRootsConfig> {
            self.runtime_client_roots.as_ref()
        }

        fn effective_client_roots_config<'a>(
            &'a self,
            cfg: &'a AppConfig,
        ) -> &'a ClientRootsConfig {
            self.runtime_client_roots
                .as_ref()
                .unwrap_or(&cfg.client_roots)
        }

        fn effective_client_roots(&self, cfg: &AppConfig) -> ResolvedClientRoots {
            self.effective_client_roots_config(cfg).resolve_with(cfg)
        }

        pub fn conn(&self) -> WpResult<MutexGuard<'_, Connection>> {
            self.conn
                .lock()
                .map_err(|_| WpError::Database("database mutex poisoned".to_string()))
        }

        pub fn config(&self) -> WpResult<AppConfig> {
            self.config
                .lock()
                .map(|g| g.clone())
                .map_err(|_| WpError::Config("config mutex poisoned".to_string()))
        }

        pub fn get_settings(&self) -> WpResult<AppSettingsDto> {
            Ok(self
                .config()?
                .to_settings_dto_with(&self.runtime_relay_overrides))
        }

        pub fn update_settings(&self, req: UpdateSettingsRequest) -> WpResult<AppSettingsDto> {
            let mut guard = self
                .config
                .lock()
                .map_err(|_| WpError::Config("config mutex poisoned".to_string()))?;
            let mut candidate = guard.clone();
            candidate.apply_update(req)?;
            candidate.save(&self.data_root)?;
            *guard = candidate;
            Ok(guard.to_settings_dto_with(&self.runtime_relay_overrides))
        }

        pub fn effective_relay_credentials(&self) -> WpResult<(Option<String>, Option<String>)> {
            let cfg = self.config()?;
            Ok((
                cfg.effective_relay_url(&self.runtime_relay_overrides),
                cfg.effective_relay_token(&self.runtime_relay_overrides),
            ))
        }

        pub fn effective_decisions_config(&self) -> WpResult<(String, String, Option<String>)> {
            let cfg = self.config()?;
            Ok(cfg.effective_decisions_config())
        }

        pub fn decisions_daily_limit(&self) -> WpResult<Option<u64>> {
            let cfg = self.config()?;
            Ok(cfg.decisions_daily_limit)
        }

        pub fn record_decisions_usage(&self, input: DecisionsCallRecordInput) -> WpResult<()> {
            let conn = self.conn()?;
            crate::decisions_usage::record_decisions_usage(&conn, input)
        }

        pub fn get_decisions_usage_summary(&self) -> WpResult<DecisionsUsageSummaryDto> {
            let cfg = self.config()?;
            let (_, _, key_opt) = cfg.effective_decisions_config();
            let key_hash = key_opt.as_deref().map(crate::decisions_usage::hash_api_key);
            let conn = self.conn()?;
            crate::decisions_usage::get_decisions_usage_summary(
                &conn,
                key_hash.as_deref(),
                cfg.decisions_daily_limit,
            )
        }

        pub fn reset_decisions_usage(&self, current_key_only: bool) -> WpResult<usize> {
            let key_hash = if current_key_only {
                let cfg = self.config()?;
                cfg.effective_decisions_config()
                    .2
                    .as_deref()
                    .map(crate::decisions_usage::hash_api_key)
            } else {
                None
            };
            let conn = self.conn()?;
            crate::decisions_usage::reset_decisions_usage(&conn, key_hash.as_deref())
        }

        pub fn get_client_diagnostics(
            &self,
        ) -> WpResult<crate::client_registry::ClientDiagnosticsOverviewDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            let mut counts: std::collections::BTreeMap<String, u32> =
                std::collections::BTreeMap::new();
            let mut stmt = conn.prepare(
                "SELECT LOWER(TRIM(client)), COUNT(*) FROM sessions GROUP BY LOWER(TRIM(client))",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?;
            for row in rows.flatten() {
                if !row.0.is_empty() {
                    counts.insert(row.0, row.1);
                }
            }
            Ok(crate::client_registry::compute_client_diagnostics(
                &conn,
                &self.data_root,
                &resolved,
                &counts,
            ))
        }

        pub fn dismiss_client_diagnostic(&self, client_id: &str, code: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::client_registry::dismiss_client_diagnostic(&conn, client_id, code)
        }

        pub fn restore_client_diagnostic(&self, client_id: &str, code: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::client_registry::restore_client_diagnostic(&conn, client_id, code)
        }

        pub fn sanitize_for_external_decision(&self, raw: &str) -> WpResult<String> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            let projects = crate::projects::list_projects(
                &conn,
                cfg.stale_days,
                ListProjectsQuery::default(),
            )?;
            let paths: Vec<String> = projects.into_iter().filter_map(|p| p.local_path).collect();
            Ok(crate::relay_sync::sanitize_for_external_decision(
                raw,
                &self.data_root,
                &paths,
            ))
        }

        pub fn prepare_relay_sync_request(&self) -> WpResult<RelaySyncRequest> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::relay_sync::prepare_relay_sync_request_with_roots(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
            )
        }

        pub fn apply_relay_sync_response(
            &self,
            resp: RelaySyncResponse,
            pushed_projects: usize,
        ) -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
            let conn = self.conn()?;
            crate::relay_sync::apply_relay_sync_response(&conn, resp, pushed_projects)
        }

        pub fn apply_relay_sync_response_with_pushed(
            &self,
            resp: RelaySyncResponse,
            pushed_projects: usize,
            pushed_idea_ids: &[String],
        ) -> WpResult<(RelaySyncResultDto, Vec<IdeaDto>)> {
            let conn = self.conn()?;
            crate::relay_sync::apply_relay_sync_response_with_pushed(
                &conn,
                resp,
                pushed_projects,
                pushed_idea_ids,
            )
        }

        // --- Ideas (F03) ---
        pub fn create_idea(&self, req: CreateIdeaRequest) -> WpResult<IdeaDto> {
            let conn = self.conn()?;
            crate::ideas::create_idea(&conn, req)
        }

        pub fn upsert_remote_idea(&self, remote: RelayIdeaDto) -> WpResult<IdeaDto> {
            let conn = self.conn()?;
            crate::ideas::upsert_remote_idea(&conn, remote)
        }

        pub fn list_ideas(&self, query: ListIdeasQuery) -> WpResult<Vec<IdeaDto>> {
            let conn = self.conn()?;
            crate::ideas::list_ideas(&conn, query)
        }

        pub fn get_idea(&self, id: &str) -> WpResult<IdeaDto> {
            let conn = self.conn()?;
            crate::ideas::get_idea_by_id(&conn, id)
        }

        pub fn update_idea(&self, id: &str, req: UpdateIdeaRequest) -> WpResult<IdeaDto> {
            let conn = self.conn()?;
            crate::ideas::update_idea(&conn, id, req)
        }

        pub fn delete_idea(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::ideas::delete_idea(&conn, id)
        }

        pub fn incubate_idea(
            &self,
            idea_id: &str,
            req: IncubateIdeaRequest,
        ) -> WpResult<IncubateIdeaResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::ideas::incubate_idea(&conn, &self.data_root, cfg.stale_days, idea_id, req)
        }

        // --- Projects (F04) ---
        pub fn create_project(&self, req: CreateProjectRequest) -> WpResult<ProjectDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::projects::create_project(&conn, &self.data_root, cfg.stale_days, req)
        }

        pub fn list_projects(&self, query: ListProjectsQuery) -> WpResult<Vec<ProjectDto>> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::projects::list_projects(&conn, cfg.stale_days, query)
        }

        pub fn resolve_project(&self, slug_or_path: &str) -> WpResult<ProjectDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::projects::resolve_project(&conn, cfg.stale_days, slug_or_path)
        }

        pub fn update_project(
            &self,
            id_or_slug: &str,
            req: UpdateProjectRequest,
        ) -> WpResult<ProjectDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::projects::update_project(&conn, &self.data_root, cfg.stale_days, id_or_slug, req)
        }

        pub fn delete_project(&self, id_or_slug: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::projects::delete_project(&conn, &self.data_root, id_or_slug)
        }

        // --- Multi-Client Project Auto-Discovery & Import ---
        pub fn discover_client_projects(&self) -> WpResult<ProjectDiscoveryResult> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_discovery::discover_client_projects(&conn, &resolved)
        }

        pub fn discover_client_projects_query(
            &self,
            query: DiscoverProjectsQuery,
        ) -> WpResult<ProjectDiscoveryResult> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_discovery::discover_client_projects_with_query(&conn, &resolved, query)
        }

        pub fn discover_client_projects_with_roots(
            &self,
            roots: &ClientRootsConfig,
        ) -> WpResult<ProjectDiscoveryResult> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            let conn = self.conn()?;
            crate::project_discovery::discover_client_projects(&conn, &resolved)
        }

        pub fn import_discovered_projects(
            &self,
            req: ImportProjectsRequest,
        ) -> WpResult<ImportProjectsResult> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_discovery::import_discovered_projects(
                &conn,
                &self.data_root,
                cfg.stale_days,
                &resolved,
                req,
            )
        }

        pub fn import_discovered_projects_with_roots(
            &self,
            roots: &ClientRootsConfig,
            req: ImportProjectsRequest,
        ) -> WpResult<ImportProjectsResult> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            let conn = self.conn()?;
            crate::project_discovery::import_discovered_projects(
                &conn,
                &self.data_root,
                cfg.stale_days,
                &resolved,
                req,
            )
        }

        // --- Handoffs & MCP Core Contracts ---
        pub fn capture_idea(&self, input: CaptureIdeaInput) -> WpResult<CaptureIdeaOutput> {
            let idea = self.create_idea(CreateIdeaRequest {
                title: Some(input.title),
                body: input.body,
                tags: input.tags.unwrap_or_default(),
                project_hint: input.project_hint,
                source: Some("mcp".to_string()),
                ..Default::default()
            })?;
            Ok(CaptureIdeaOutput {
                idea_id: idea.id,
                created_at: idea.created_at,
            })
        }

        pub fn handoff_update(&self, input: HandoffUpdateInput) -> WpResult<HandoffUpdateOutput> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::handoffs::handoff_update(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                self.sync_adapter.as_ref(),
                input,
            )
        }

        pub fn get_project_context(
            &self,
            input: GetProjectContextInput,
        ) -> WpResult<GetProjectContextOutput> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::handoffs::get_project_context(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                &input.project_slug_or_path,
            )
        }

        pub fn list_recent_handoffs(
            &self,
            project_id: &str,
            limit: usize,
        ) -> WpResult<Vec<HandoffDto>> {
            let conn = self.conn()?;
            crate::handoffs::list_recent_handoffs(&conn, project_id, limit)
        }

        pub fn search_memory(&self, input: SearchMemoryInput) -> WpResult<SearchMemoryOutput> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::search::search_memory(&conn, &self.data_root, cfg.stale_days, input)
        }

        // --- Analytics (F05) ---
        pub fn project_analytics(
            &self,
            id_or_slug: &str,
            window_days: Option<u32>,
        ) -> WpResult<ProjectAnalyticsDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::analytics::project_analytics(&conn, cfg.stale_days, id_or_slug, window_days)
        }

        pub fn global_analytics(&self, window_days: Option<u32>) -> WpResult<GlobalAnalyticsDto> {
            Ok(self.global_analytics_enriched(window_days)?.base)
        }

        pub fn global_analytics_enriched(
            &self,
            window_days: Option<u32>,
        ) -> WpResult<EnrichedGlobalAnalyticsDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::analytics::global_analytics_with_roots(
                &conn,
                cfg.stale_days,
                window_days,
                Some(&resolved),
                Some(&self.data_root),
            )
        }

        // --- Capsule & Review & Changelog (F06 / F07) ---
        pub fn generate_handoff_capsule(&self, id_or_slug: &str) -> WpResult<HandoffCapsuleDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::capsule::generate_handoff_capsule(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                id_or_slug,
            )
        }

        pub fn generate_output_review_card(
            &self,
            id_or_slug: &str,
            window_days: Option<u32>,
        ) -> WpResult<OutputReviewCardDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::review::generate_output_review_card(
                &conn,
                cfg.stale_days,
                id_or_slug,
                window_days,
            )
        }

        pub fn export_changelog(
            &self,
            id_or_slug: &str,
            req: ExportChangelogRequest,
        ) -> WpResult<ExportChangelogResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::review::export_changelog(&conn, &self.data_root, cfg.stale_days, id_or_slug, req)
        }

        // --- Git (F12) ---
        pub fn git_status(&self, id_or_slug: &str) -> WpResult<GitStatusDto> {
            let project = self.resolve_project(id_or_slug)?;
            crate::git::inspect_status(project.local_path.as_deref())
        }

        pub fn git_snapshot(
            &self,
            id_or_slug: &str,
            note: Option<String>,
        ) -> WpResult<GitSnapshotDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::git::create_snapshot(&conn, cfg.stale_days, id_or_slug, note)
        }

        pub fn git_wip(&self, id_or_slug: &str, req: CreateWipRequest) -> WpResult<GitWipResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::git::create_wip_snapshot(&conn, &self.data_root, cfg.stale_days, id_or_slug, req)
        }

        pub fn git_wip_rollback(
            &self,
            id_or_slug: &str,
            req: RollbackWipRequest,
        ) -> WpResult<GitWipRollbackResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::git::rollback_to_wip(&conn, cfg.stale_days, id_or_slug, req)
        }

        pub fn git_head_rollback(&self, id_or_slug: &str) -> WpResult<GitWipRollbackResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::git::rollback_to_head(&conn, cfg.stale_days, id_or_slug)
        }

        // --- Context Health & Slimming (F14) ---
        pub fn context_health(&self, id_or_slug: &str) -> WpResult<ContextHealthDto> {
            let cfg = self.config()?;
            let project = self.resolve_project(id_or_slug)?;
            crate::context::inspect_health(
                &self.data_root,
                &project.id,
                &project.slug,
                None,
                cfg.context_budget_tokens,
            )
        }

        pub fn slim_context(
            &self,
            id_or_slug: &str,
            req: SlimContextRequest,
        ) -> WpResult<SlimContextResponse> {
            let project = self.resolve_project(id_or_slug)?;
            crate::context::slim_and_archive(&self.data_root, &project.slug, req)
        }

        // --- Knowledge Promotion (F15) ---
        pub fn promote_knowledge(
            &self,
            id_or_slug: &str,
            req: PromoteKnowledgeRequest,
        ) -> WpResult<PromoteKnowledgeResponse> {
            let trigger_sync = req.trigger_sync;
            let target_kind = req.target_kind;
            let cfg = self.config()?;
            let mut resp = {
                let conn = self.conn()?;
                crate::knowledge::promote_knowledge(
                    &conn,
                    &self.data_root,
                    cfg.stale_days,
                    id_or_slug,
                    req,
                )?
            };
            if trigger_sync && target_kind == PromotionTargetKind::GlobalRule {
                let apply_res = self.sync_apply(SyncApplyRequest::default())?;
                resp.synced_targets = apply_res.applied_targets;
            }
            Ok(resp)
        }

        // --- Skills & Global Rules SSOT (F08) ---
        pub fn list_workbench_skills(
            &self,
            query: SkillWorkbenchListQuery,
        ) -> WpResult<SkillWorkbenchListResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_workbench::list_workbench_skills_with_conn(
                &conn,
                &self.data_root,
                &resolved,
                query,
            )
        }

        pub fn install_skill_bundle(
            &self,
            req: InstallSkillBundleRequest,
        ) -> WpResult<InstallSkillBundleResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_workbench::install_skill_bundle(&conn, &self.data_root, &resolved, req)
        }

        pub fn get_workbench_skill_detail(
            &self,
            slug: &str,
            query: SkillWorkbenchDetailQuery,
        ) -> WpResult<ManagedSkillDetailDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            crate::skill_workbench::get_workbench_skill_detail(
                &self.data_root,
                &resolved,
                slug,
                query,
            )
        }

        pub fn upsert_workbench_skill(
            &self,
            req: UpsertWorkbenchSkillRequest,
        ) -> WpResult<SkillWorkbenchMutationResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_workbench::upsert_workbench_skill(&conn, &self.data_root, &resolved, req)
        }

        pub fn sync_workbench_skill(
            &self,
            slug: &str,
            req: SyncWorkbenchSkillRequest,
        ) -> WpResult<SkillWorkbenchMutationResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_workbench::sync_workbench_skill(
                &conn,
                &self.data_root,
                &resolved,
                slug,
                req,
            )
        }

        pub fn delete_workbench_skill(
            &self,
            slug: &str,
            query: DeleteWorkbenchSkillQuery,
        ) -> WpResult<SkillWorkbenchMutationResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_workbench::delete_workbench_skill(
                &conn,
                &self.data_root,
                &resolved,
                slug,
                query,
            )
        }

        pub fn batch_delete_workbench_skills(
            &self,
            req: BatchDeleteSkillsRequest,
        ) -> WpResult<BatchDeleteSkillsResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_workbench::batch_delete_workbench_skills(
                &conn,
                &self.data_root,
                &resolved,
                req,
            )
        }

        pub fn list_skill_backups(
            &self,
            slug: &str,
        ) -> WpResult<Vec<crate::dto::workbench::SkillBackupItemDto>> {
            crate::skill_workbench::list_skill_backups(&self.data_root, slug)
        }

        pub fn diff_skill_backup(
            &self,
            slug: &str,
            backup_id: &str,
            client: Option<ClientSource>,
        ) -> WpResult<crate::dto::workbench::SkillBackupDiffResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            crate::skill_workbench::diff_skill_backup(
                &self.data_root,
                &resolved,
                slug,
                backup_id,
                client,
            )
        }

        pub fn restore_skill_backup(
            &self,
            slug: &str,
            req: crate::dto::workbench::RestoreSkillBackupRequest,
        ) -> WpResult<crate::dto::workbench::RestoreSkillBackupResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            crate::skill_workbench::restore_skill_backup(&self.data_root, &resolved, slug, req)
        }

        pub fn get_instructions_overview(&self) -> WpResult<InstructionsOverviewResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instructions::get_instructions_overview(&conn, &self.data_root, &resolved)
        }

        pub fn update_client_instruction(
            &self,
            client: ClientSource,
            req: UpdateClientInstructionRequest,
        ) -> WpResult<ClientInstructionDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instructions::update_client_instruction(
                &conn,
                &self.data_root,
                &resolved,
                client,
                req,
            )
        }

        pub fn update_extra_client_instruction(
            &self,
            client_id: &str,
            req: UpdateClientInstructionRequest,
        ) -> WpResult<crate::dto::workbench::ExtraClientInstructionDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instructions::update_extra_client_instruction(
                &conn,
                &self.data_root,
                &resolved,
                client_id,
                req,
            )
        }

        pub fn sync_client_instructions(
            &self,
            req: SyncInstructionsRequest,
        ) -> WpResult<SyncInstructionsResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instructions::sync_client_instructions(&conn, &self.data_root, &resolved, req)
        }

        pub fn list_project_agent_files(&self) -> WpResult<ProjectAgentsOverviewResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::instructions::list_project_agent_files(&conn, cfg.stale_days)
        }

        pub fn update_project_agent_file(
            &self,
            req: UpdateProjectAgentFileRequest,
        ) -> WpResult<ProjectAgentFileDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::instructions::update_project_agent_file(
                &conn,
                &self.data_root,
                cfg.stale_days,
                req,
            )
        }

        pub fn delete_project_agent_file(
            &self,
            req: DeleteProjectAgentFileRequest,
        ) -> WpResult<DeleteProjectAgentFileResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::instructions::delete_project_agent_file(
                &conn,
                &self.data_root,
                cfg.stale_days,
                req,
            )
        }

        pub fn list_skills(&self) -> WpResult<Vec<SkillSummaryDto>> {
            let conn = self.conn()?;
            crate::skills::list_skills(&conn, &self.data_root)
        }

        pub fn discover_skills(
            &self,
            req: DiscoverSkillsRequest,
        ) -> WpResult<DiscoverSkillsResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            crate::skills::discover_skills(&self.data_root, &resolved, req)
        }

        pub fn discover_skills_with_roots(
            &self,
            roots: &ClientRootsConfig,
            req: DiscoverSkillsRequest,
        ) -> WpResult<DiscoverSkillsResponse> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            crate::skills::discover_skills(&self.data_root, &resolved, req)
        }

        pub fn import_skills(&self, req: ImportSkillsRequest) -> WpResult<ImportSkillsResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skills::import_skills(&conn, &self.data_root, &resolved, req)
        }

        pub fn get_global_rules(&self) -> WpResult<GlobalRulesDto> {
            crate::skills::get_global_rules(&self.data_root)
        }

        pub fn update_global_rules(
            &self,
            req: UpdateGlobalRulesRequest,
        ) -> WpResult<GlobalRulesDto> {
            crate::skills::update_global_rules(&self.data_root, req)
        }

        // --- Personalized Prompts (4-Client Sync) ---
        pub fn list_prompt_presets(&self) -> WpResult<Vec<PromptPresetDto>> {
            let conn = self.conn()?;
            crate::prompts::list_prompt_presets(&conn)
        }

        pub fn create_prompt_preset(
            &self,
            req: CreatePromptPresetRequest,
        ) -> WpResult<PromptPresetDto> {
            let conn = self.conn()?;
            crate::prompts::create_prompt_preset(&conn, req)
        }

        pub fn update_prompt_preset(
            &self,
            id: &str,
            req: UpdatePromptPresetRequest,
        ) -> WpResult<PromptPresetDto> {
            let conn = self.conn()?;
            crate::prompts::update_prompt_preset(&conn, id, req)
        }

        pub fn delete_prompt_preset(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::prompts::delete_prompt_preset(&conn, id)
        }

        // --- Multi-Client Syncer & Rollback (F09 / F10) ---
        pub fn sync_preview(&self, req: SyncPreviewRequest) -> WpResult<SyncPreviewResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::sync_preview(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                &resolved,
                req,
            )
        }

        pub fn sync_preview_with_roots(
            &self,
            roots: &ClientRootsConfig,
            req: SyncPreviewRequest,
        ) -> WpResult<SyncPreviewResponse> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            let conn = self.conn()?;
            crate::sync::sync_preview(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                &resolved,
                req,
            )
        }

        pub fn sync_apply(&self, req: SyncApplyRequest) -> WpResult<SyncApplyResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::sync_apply(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                &resolved,
                req,
            )
        }

        pub fn sync_apply_with_roots(
            &self,
            roots: &ClientRootsConfig,
            req: SyncApplyRequest,
        ) -> WpResult<SyncApplyResponse> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            let conn = self.conn()?;
            crate::sync::sync_apply(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                &resolved,
                req,
            )
        }

        pub fn sync_rollback(&self, req: SyncRollbackRequest) -> WpResult<SyncRollbackResponse> {
            let conn = self.conn()?;
            crate::sync::sync_rollback_locked(&conn, &self.data_root, req)
        }

        // --- Safe MCP Registration / Rollback (F11) ---
        pub fn mcp_register(&self, req: McpRegisterRequest) -> WpResult<McpActionResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::mcp::mcp_register(&conn, &self.data_root, &resolved, req)
        }

        pub fn mcp_register_with_roots(
            &self,
            roots: &ClientRootsConfig,
            req: McpRegisterRequest,
        ) -> WpResult<McpActionResponse> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            let conn = self.conn()?;
            crate::sync::mcp::mcp_register(&conn, &self.data_root, &resolved, req)
        }

        pub fn mcp_rollback(&self, req: SyncRollbackRequest) -> WpResult<SyncRollbackResponse> {
            let conn = self.conn()?;
            crate::sync::mcp::mcp_rollback_locked(&conn, &self.data_root, req)
        }

        // --- Read-Only Session Log Indexer & Search (F17) ---
        pub fn index_sessions(&self, req: IndexSessionsRequest) -> WpResult<IndexSessionsResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            let roots = SessionSourceRoots::from_client_roots_with_conn(
                &conn,
                self.effective_client_roots_config(&cfg),
                &cfg,
                &self.data_root,
            );
            crate::sessions::index_sessions(&conn, &roots, req)
        }

        pub fn index_sessions_with_roots(
            &self,
            roots: &SessionSourceRoots,
            req: IndexSessionsRequest,
        ) -> WpResult<IndexSessionsResponse> {
            let conn = self.conn()?;
            crate::sessions::index_sessions(&conn, roots, req)
        }

        pub fn search_sessions(
            &self,
            query: SessionSearchQuery,
        ) -> WpResult<SessionSearchResponse> {
            let conn = self.conn()?;
            crate::sessions::search_sessions(&conn, query)
        }

        pub fn list_recent_sessions(
            &self,
            client: Option<ClientSource>,
            limit: Option<usize>,
        ) -> WpResult<SessionSearchResponse> {
            let conn = self.conn()?;
            crate::sessions::list_recent_sessions(&conn, client, limit)
        }

        pub fn get_session_detail(&self, id: &str) -> WpResult<SessionDetailDto> {
            let conn = self.conn()?;
            crate::sessions::get_session_detail(&conn, id)
        }

        pub fn export_session_zip(&self, id: &str) -> WpResult<SessionExportOutcome> {
            let conn = self.conn()?;
            crate::sessions::export_session_zip(&conn, id)
        }

        pub fn export_sessions_zip(&self, ids: &[String]) -> WpResult<SessionExportOutcome> {
            let conn = self.conn()?;
            crate::sessions::export_sessions_zip(&conn, ids)
        }

        // --- Read-Only External Usage & Quota Aggregator (R3) ---
        pub fn get_usage_summary_static(
            &self,
            window_days: Option<u32>,
        ) -> WpResult<UsageSummaryDto> {
            let cfg = self.config()?;
            let allow_system = self.effective_client_roots_config(&cfg).use_system_defaults;
            let sources = crate::config::resolve_usage_sources_with_system_defaults(allow_system);
            crate::usage::collect_static_usage_summary(&sources, window_days)
        }

        pub fn resolve_cpa_probe_target(&self) -> WpResult<(Option<String>, Option<String>)> {
            let cfg = self.config()?;
            let allow_system = self.effective_client_roots_config(&cfg).use_system_defaults;
            let sources = crate::config::resolve_usage_sources_with_system_defaults(allow_system);
            let mgmt_key = crate::usage::read_cpa_management_key(&sources.cpa_data_dirs);
            Ok((sources.cpa_usage_url, mgmt_key))
        }

        // --- Project Milestones, Local Git PR/Tag & Shipped Pulse ---
        pub fn list_project_milestones(
            &self,
            project_id_or_slug: &str,
        ) -> WpResult<Vec<ProjectMilestoneDto>> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::progress::list_project_milestones(&conn, cfg.stale_days, project_id_or_slug)
        }

        pub fn create_project_milestone(
            &self,
            project_id_or_slug: &str,
            req: CreateMilestoneRequest,
        ) -> WpResult<ProjectMilestoneDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::progress::create_project_milestone(
                &conn,
                cfg.stale_days,
                project_id_or_slug,
                req,
            )
        }

        pub fn update_project_milestone(
            &self,
            milestone_id: &str,
            req: UpdateMilestoneRequest,
        ) -> WpResult<ProjectMilestoneDto> {
            let conn = self.conn()?;
            crate::progress::update_project_milestone(&conn, milestone_id, req)
        }

        pub fn delete_project_milestone(&self, milestone_id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::progress::delete_project_milestone(&conn, milestone_id)
        }

        pub fn list_project_verifications(
            &self,
            project_id_or_slug: &str,
            limit_commits: Option<usize>,
        ) -> WpResult<crate::dto::progress::ProjectVerificationsResponse> {
            let conn = self.conn()?;
            crate::verifications::list_project_verifications(
                &conn,
                project_id_or_slug,
                limit_commits,
            )
        }

        pub fn record_commit_verification(
            &self,
            project_id_or_slug: &str,
            req: crate::dto::progress::RecordVerificationRequest,
        ) -> WpResult<crate::dto::progress::CommitVerificationDto> {
            let conn = self.conn()?;
            crate::verifications::record_commit_verification(&conn, project_id_or_slug, req)
        }

        pub fn mcp_record_verification(
            &self,
            input: crate::dto::mcp::RecordVerificationInput,
        ) -> WpResult<crate::dto::progress::CommitVerificationDto> {
            let req = crate::dto::progress::RecordVerificationRequest {
                commit_sha: input.commit_sha,
                branch: input.branch,
                check_kind: input.check_kind,
                status: input.status,
                label: input.label,
                command: input.command,
                exit_code: input.exit_code,
                summary: input.summary,
                log_excerpt: input.log_excerpt,
                source: Some("mcp".to_string()),
                external_url: None,
            };
            self.record_commit_verification(&input.project_slug_or_path, req)
        }

        pub fn apply_milestone_template(
            &self,
            project_id_or_slug: &str,
            req: ApplyMilestoneTemplateRequest,
        ) -> WpResult<Vec<ProjectMilestoneDto>> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::progress::apply_milestone_template(
                &conn,
                cfg.stale_days,
                project_id_or_slug,
                req,
            )
        }

        pub fn get_project_progress(
            &self,
            project_id_or_slug: &str,
            force_refresh: bool,
        ) -> WpResult<ProjectProgressDetailDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::progress::get_project_progress(
                &conn,
                cfg.stale_days,
                project_id_or_slug,
                force_refresh,
            )
        }

        pub fn get_global_shipped_pulse(
            &self,
            window_days: Option<u32>,
            limit: Option<usize>,
        ) -> WpResult<GlobalShippedPulseDto> {
            self.get_global_shipped_pulse_with_refresh(window_days, limit, false)
        }

        pub fn get_global_shipped_pulse_with_refresh(
            &self,
            window_days: Option<u32>,
            limit: Option<usize>,
            force_refresh: bool,
        ) -> WpResult<GlobalShippedPulseDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::progress::get_global_shipped_pulse_with_refresh(
                &conn,
                cfg.stale_days,
                window_days,
                limit,
                force_refresh,
            )
        }

        // --- GitHub Integration ---
        pub fn get_github_account_status(&self) -> WpResult<GitHubAccountStatusDto> {
            let conn = self.conn()?;
            crate::github::get_github_account_status(&conn)
        }

        pub fn get_github_token_internal(&self) -> WpResult<Option<String>> {
            let conn = self.conn()?;
            crate::github::get_github_token_internal(&conn)
        }

        pub fn save_github_account(
            &self,
            token: &str,
            username: &str,
        ) -> WpResult<GitHubAccountStatusDto> {
            let conn = self.conn()?;
            crate::github::save_github_account(&conn, token, username)
        }

        pub fn clear_github_account(&self) -> WpResult<GitHubAccountStatusDto> {
            let conn = self.conn()?;
            crate::github::clear_github_account(&conn)
        }

        pub fn save_github_repos_catalog(
            &self,
            repos: &[GitHubRepoItemDto],
        ) -> WpResult<GitHubAccountStatusDto> {
            let conn = self.conn()?;
            crate::github::save_github_repos_catalog(&conn, repos)
        }

        pub fn list_cached_github_repos(&self) -> WpResult<Vec<GitHubRepoItemDto>> {
            let conn = self.conn()?;
            crate::github::list_cached_github_repos(&conn)
        }

        pub fn save_github_repo_snapshot(&self, snapshot: &GitHubRepoSnapshotDto) -> WpResult<()> {
            let conn = self.conn()?;
            crate::github::save_github_repo_snapshot(&conn, snapshot)
        }

        pub fn get_cached_github_repo_snapshot(
            &self,
            owner_repo: &str,
        ) -> WpResult<Option<GitHubRepoSnapshotDto>> {
            let conn = self.conn()?;
            crate::github::get_cached_github_repo_snapshot(&conn, owner_repo)
        }

        pub fn list_linked_github_project_sync_targets(
            &self,
        ) -> WpResult<Vec<crate::github::LinkedGitHubProjectSyncTarget>> {
            let conn = self.conn()?;
            crate::github::list_linked_github_project_sync_targets(&conn)
        }

        pub fn auto_match_projects_to_github(
            &self,
            repos: &[GitHubRepoItemDto],
        ) -> WpResult<GitHubAutoMatchResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::github::auto_match_projects_to_github(&conn, cfg.stale_days, repos)
        }

        pub fn import_github_repos(
            &self,
            req: ImportGitHubReposRequest,
        ) -> WpResult<ImportGitHubReposResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::github::import_github_repos(&conn, &self.data_root, cfg.stale_days, req)
        }

        pub fn resolved_client_roots(&self) -> WpResult<ResolvedClientRoots> {
            let cfg = self.config()?;
            Ok(self.effective_client_roots(&cfg))
        }

        pub fn effective_github_oauth_client_id(&self) -> WpResult<Option<String>> {
            let cfg = self.config()?;
            Ok(cfg.effective_github_oauth_client_id())
        }

        pub fn sync_tracked_projects_activity(
            &self,
        ) -> WpResult<crate::project_discovery::ProjectActivitySyncOutcome> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_discovery::sync_tracked_projects_activity(&conn, &resolved)
        }

        // --- Workflow Intelligence, Skill Reputation, Instructions Audit & Read-Only AI Advisor ---
        pub fn get_workflow_habits(
            &self,
            window_days: Option<u32>,
        ) -> WpResult<crate::dto::intelligence::WorkflowHabitsDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::habits::compute_workflow_habits(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
                window_days.unwrap_or(30),
            )
        }

        pub fn list_project_hover_tags(
            &self,
        ) -> WpResult<std::collections::BTreeMap<String, crate::habits::ProjectHoverTagDto>>
        {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::habits::list_project_hover_tags(&conn, cfg.stale_days)
        }

        pub fn list_experience_cards(
            &self,
            include_dismissed: bool,
        ) -> WpResult<Vec<crate::dto::intelligence::HabitExperienceCardDto>> {
            let conn = self.conn()?;
            crate::habits::list_experience_cards(&conn, include_dismissed)
        }

        pub fn upsert_experience_card(
            &self,
            req: crate::dto::intelligence::UpsertExperienceCardRequest,
        ) -> WpResult<crate::dto::intelligence::HabitExperienceCardDto> {
            let conn = self.conn()?;
            crate::habits::upsert_experience_card(&conn, req)
        }

        pub fn patch_experience_card(
            &self,
            id: &str,
            req: crate::dto::intelligence::PatchExperienceCardRequest,
        ) -> WpResult<crate::dto::intelligence::HabitExperienceCardDto> {
            let conn = self.conn()?;
            crate::habits::patch_experience_card(&conn, id, req)
        }

        pub fn delete_experience_card(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::habits::delete_experience_card(&conn, id)
        }

        pub fn list_work_modes(
            &self,
        ) -> WpResult<Vec<crate::dto::intelligence::WorkModeProfileDto>> {
            let conn = self.conn()?;
            crate::habits::list_work_modes(&conn)
        }

        pub fn upsert_work_mode(
            &self,
            req: crate::dto::intelligence::UpsertWorkModeRequest,
        ) -> WpResult<crate::dto::intelligence::WorkModeProfileDto> {
            let conn = self.conn()?;
            crate::habits::upsert_work_mode(&conn, req)
        }

        pub fn activate_work_mode(
            &self,
            id: &str,
        ) -> WpResult<crate::dto::intelligence::WorkModeProfileDto> {
            let conn = self.conn()?;
            crate::habits::activate_work_mode(&conn, id)
        }

        pub fn delete_work_mode(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::habits::delete_work_mode(&conn, id)
        }

        pub fn upsert_session_feedback(
            &self,
            session_id: &str,
            req: crate::dto::intelligence::UpsertSessionFeedbackRequest,
        ) -> WpResult<crate::dto::intelligence::SessionFeedbackTagDto> {
            let conn = self.conn()?;
            crate::habits::upsert_session_feedback(&conn, session_id, req)
        }

        pub fn list_session_resume_groups(
            &self,
            limit: Option<usize>,
        ) -> WpResult<Vec<crate::dto::intelligence::SessionResumeGroupDto>> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::habits::list_session_resume_groups(&conn, cfg.stale_days, limit.unwrap_or(50))
        }

        pub fn get_skill_audit_overview(
            &self,
        ) -> WpResult<crate::dto::intelligence::SkillAuditOverviewDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_intel::compute_skill_audit_overview(&conn, &self.data_root, &resolved)
        }

        pub fn get_skill_reputation_cache(
            &self,
            slug: &str,
        ) -> WpResult<Option<crate::dto::intelligence::SkillReputationDto>> {
            let conn = self.conn()?;
            crate::skill_intel::get_skill_reputation_cache(&conn, slug)
        }

        pub fn save_skill_reputation_cache(
            &self,
            slug: &str,
            rep: &crate::dto::intelligence::SkillReputationDto,
        ) -> WpResult<()> {
            let conn = self.conn()?;
            crate::skill_intel::save_skill_reputation_cache(&conn, slug, rep)
        }

        pub fn upsert_skill_user_review(
            &self,
            slug: &str,
            req: crate::dto::intelligence::UpsertSkillReviewRequest,
        ) -> WpResult<crate::dto::intelligence::SkillUserReviewDto> {
            let conn = self.conn()?;
            crate::skill_intel::upsert_skill_user_review(&conn, slug, req)
        }

        pub fn simulate_skill_trigger(
            &self,
            req: crate::dto::intelligence::SimulateSkillTriggerRequest,
        ) -> WpResult<crate::dto::intelligence::SimulateSkillTriggerResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_intel::simulate_skill_trigger(&conn, &self.data_root, &resolved, req)
        }

        pub fn set_skill_routing_mode(
            &self,
            slug: &str,
            mode: crate::dto::intelligence::SkillRoutingMode,
        ) -> WpResult<crate::dto::intelligence::SkillRoutingPolicyDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_routing::set_skill_routing_mode(
                &conn,
                &self.data_root,
                &resolved,
                slug,
                mode,
            )
        }

        pub fn batch_set_skill_routing_mode(
            &self,
            req: crate::dto::intelligence::BatchUpdateSkillRoutingRequest,
        ) -> WpResult<crate::dto::intelligence::BatchUpdateSkillRoutingResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_routing::batch_set_skill_routing_mode(
                &conn,
                &self.data_root,
                &resolved,
                req,
            )
        }

        pub fn collect_routable_skills(
            &self,
            include_pinned: bool,
        ) -> WpResult<Vec<crate::skill_routing::RoutableSkillCandidate>> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::skill_routing::collect_routable_skills(
                &conn,
                &self.data_root,
                &resolved,
                include_pinned,
            )
        }

        pub fn resolve_effective_rules(
            &self,
            req: crate::dto::intelligence::ResolveEffectiveRulesRequest,
        ) -> WpResult<crate::dto::intelligence::ResolveEffectiveRulesResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::rule_resolver::resolve_effective_rules(&conn, &resolved, req)
        }

        pub fn list_mcp_inventory(
            &self,
            project_id: Option<&str>,
        ) -> WpResult<crate::dto::intelligence::McpInventoryResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::mcp_inventory::list_mcp_inventory(&conn, &resolved, project_id)
        }

        pub fn resolve_mcp_probe_target(
            &self,
            server_id: &str,
            project_id: Option<&str>,
        ) -> WpResult<Option<crate::mcp_inventory::McpProbeTarget>> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::mcp_inventory::resolve_mcp_probe_target(&conn, &resolved, server_id, project_id)
        }

        pub fn audit_instructions(
            &self,
        ) -> WpResult<crate::dto::intelligence::InstructionAuditOverviewDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instruction_audit::audit_instructions(&conn, &self.data_root, &resolved)
        }

        pub fn create_config_snapshot(
            &self,
            req: crate::dto::intelligence::CreateConfigSnapshotRequest,
        ) -> WpResult<crate::dto::intelligence::ConfigSnapshotDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instruction_audit::create_config_snapshot(&conn, &self.data_root, &resolved, req)
        }

        pub fn list_config_snapshots(
            &self,
        ) -> WpResult<Vec<crate::dto::intelligence::ConfigSnapshotDto>> {
            let conn = self.conn()?;
            crate::instruction_audit::list_config_snapshots(&conn)
        }

        pub fn diff_config_snapshot(
            &self,
            snapshot_id: &str,
        ) -> WpResult<crate::dto::intelligence::ConfigSnapshotDiffDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instruction_audit::diff_config_snapshot(
                &conn,
                &self.data_root,
                &resolved,
                snapshot_id,
            )
        }

        pub fn get_portfolio_brief(&self) -> WpResult<crate::dto::intelligence::PortfolioBriefDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_advisor::build_portfolio_brief(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
            )
        }

        pub fn get_project_advisor_brief(
            &self,
            id_or_slug: &str,
        ) -> WpResult<crate::dto::intelligence::ProjectAdvisorBriefDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_advisor::build_project_advisor_brief(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
                id_or_slug,
            )
        }

        pub fn list_project_worktrees(
            &self,
            id_or_slug: &str,
        ) -> WpResult<Vec<crate::dto::intelligence::GitWorktreeItemDto>> {
            let project = self.resolve_project(id_or_slug)?;
            Ok(crate::project_advisor::inspect_git_worktrees(
                project.local_path.as_deref(),
            ))
        }

        pub fn build_advisor_context_bundle(
            &self,
            req: crate::dto::intelligence::BuildAdvisorContextRequest,
        ) -> WpResult<crate::dto::intelligence::AdvisorContextBundleDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_advisor::build_advisor_context_bundle(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
                req,
            )
        }

        pub fn list_advisor_reports(
            &self,
            kind: Option<&str>,
            limit: Option<usize>,
        ) -> WpResult<Vec<crate::dto::intelligence::AdvisorReportDto>> {
            let conn = self.conn()?;
            crate::project_advisor::list_advisor_reports(&conn, kind, limit.unwrap_or(20))
        }

        pub fn create_advisor_report(
            &self,
            req: crate::dto::intelligence::CreateAdvisorReportRequest,
        ) -> WpResult<crate::dto::intelligence::AdvisorReportDto> {
            let conn = self.conn()?;
            crate::project_advisor::create_advisor_report(&conn, req)
        }

        pub fn patch_advisor_report(
            &self,
            id: &str,
            req: crate::dto::intelligence::PatchAdvisorReportRequest,
        ) -> WpResult<crate::dto::intelligence::AdvisorReportDto> {
            let conn = self.conn()?;
            crate::project_advisor::patch_advisor_report(&conn, id, req)
        }

        pub fn delete_advisor_report(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::project_advisor::delete_advisor_report(&conn, id)
        }

        pub fn list_advisor_conversations(
            &self,
        ) -> WpResult<Vec<crate::dto::intelligence::AdvisorConversationDto>> {
            let conn = self.conn()?;
            crate::project_advisor::list_advisor_conversations(&conn)
        }

        pub fn create_advisor_conversation(
            &self,
            req: crate::dto::intelligence::CreateAdvisorConversationRequest,
        ) -> WpResult<crate::dto::intelligence::AdvisorConversationDto> {
            let conn = self.conn()?;
            crate::project_advisor::create_advisor_conversation(&conn, req)
        }

        pub fn delete_advisor_conversation(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::project_advisor::delete_advisor_conversation(&conn, id)
        }

        pub fn list_advisor_messages(
            &self,
            conversation_id: &str,
        ) -> WpResult<Vec<crate::dto::intelligence::AdvisorMessageDto>> {
            let conn = self.conn()?;
            crate::project_advisor::list_advisor_messages(&conn, conversation_id)
        }

        pub fn append_advisor_message(
            &self,
            conversation_id: &str,
            req: crate::dto::intelligence::AppendAdvisorMessageRequest,
        ) -> WpResult<crate::dto::intelligence::AdvisorMessageDto> {
            let conn = self.conn()?;
            crate::project_advisor::append_advisor_message(&conn, conversation_id, req)
        }

        pub fn get_workflow_brief(
            &self,
            input: crate::dto::mcp::GetWorkflowBriefInput,
        ) -> WpResult<crate::dto::mcp::GetWorkflowBriefOutput> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::project_advisor::get_workflow_brief(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
                input,
            )
        }

        pub fn distill_friction_patterns(
            &self,
            limit_sessions: Option<usize>,
        ) -> WpResult<crate::dto::intelligence::FrictionReportDto> {
            let conn = self.conn()?;
            crate::friction::distill_friction_patterns(&conn, limit_sessions.unwrap_or(50))
        }

        pub fn triage_error(
            &self,
            req: crate::dto::intelligence::ErrorTriageRequest,
        ) -> WpResult<crate::dto::intelligence::ErrorTriageResponseDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::friction::triage_error(&conn, &self.data_root, cfg.stale_days, req)
        }

        pub fn sanitize_text(
            &self,
            text: &str,
        ) -> WpResult<crate::dto::intelligence::SanitizeTextResponse> {
            let conn = self.conn()?;
            Ok(crate::friction::sanitize_text(&conn, &self.data_root, text))
        }

        pub fn recommend_task_route(
            &self,
            req: crate::dto::intelligence::TaskRouteRequest,
        ) -> WpResult<crate::dto::intelligence::TaskRouteRecommendationDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::friction::recommend_task_route(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
                req,
            )
        }

        pub fn generate_weekly_retro(
            &self,
            window_days: Option<u32>,
        ) -> WpResult<crate::dto::intelligence::WeeklyRetroDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::retro::generate_weekly_retro(
                &conn,
                &self.data_root,
                &resolved,
                cfg.stale_days,
                window_days.unwrap_or(7),
            )
        }

        pub fn get_guardrail_template(
            &self,
            client: &str,
        ) -> WpResult<crate::dto::intelligence::GuardrailTemplateDto> {
            crate::instruction_audit::get_guardrail_template(client)
        }

        // --- Multi-Workflow Orchestration, Custom Registry & Safe Sync ---

        pub fn list_workflows(
            &self,
            project_id: Option<&str>,
        ) -> WpResult<Vec<crate::dto::workflows::WorkflowConfig>> {
            let conn = self.conn()?;
            crate::workflows::list_workflows(&conn, project_id)
        }

        pub fn get_workflow(
            &self,
            workflow_id: &str,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let conn = self.conn()?;
            crate::workflows::get_workflow(&conn, workflow_id)
        }

        pub fn create_workflow(
            &self,
            req: crate::dto::workflows::CreateWorkflowRequest,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let conn = self.conn()?;
            crate::workflows::create_workflow(&conn, req)
        }

        pub fn update_workflow(
            &self,
            workflow_id: &str,
            req: crate::dto::workflows::UpdateWorkflowRequest,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let conn = self.conn()?;
            crate::workflows::update_workflow(&conn, workflow_id, req)
        }

        pub fn clone_workflow(
            &self,
            workflow_id: &str,
            req: crate::dto::workflows::CloneWorkflowRequest,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let conn = self.conn()?;
            crate::workflows::clone_workflow(&conn, workflow_id, req)
        }

        pub fn delete_workflow(&self, workflow_id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::workflows::delete_workflow(&conn, workflow_id)
        }

        pub fn reset_builtin_workflow(
            &self,
            workflow_id: &str,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let conn = self.conn()?;
            crate::workflows::reset_builtin_workflow(&conn, workflow_id)
        }

        pub fn set_workflow_projects(
            &self,
            workflow_id: &str,
            req: crate::dto::workflows::SetWorkflowProjectsRequest,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::workflows::set_workflow_projects(&conn, cfg.stale_days, workflow_id, req)
        }

        pub fn add_workflow_project(
            &self,
            workflow_id: &str,
            project_id_or_slug: &str,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::workflows::add_workflow_project(
                &conn,
                cfg.stale_days,
                workflow_id,
                project_id_or_slug,
            )
        }

        pub fn remove_workflow_project(
            &self,
            workflow_id: &str,
            project_id_or_slug: &str,
        ) -> WpResult<crate::dto::workflows::WorkflowConfig> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::workflows::remove_workflow_project(
                &conn,
                cfg.stale_days,
                workflow_id,
                project_id_or_slug,
            )
        }

        pub fn list_workflows_for_project(
            &self,
            project_id_or_path: &str,
        ) -> WpResult<Vec<crate::dto::workflows::WorkflowConfig>> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            let (_, workflows) = crate::workflows::list_workflows_for_project(
                &conn,
                cfg.stale_days,
                project_id_or_path,
            )?;
            Ok(workflows)
        }

        pub fn list_custom_models(
            &self,
            client_id: Option<&str>,
        ) -> WpResult<Vec<crate::dto::workflows::CustomModelEntry>> {
            let conn = self.conn()?;
            crate::workflows::list_custom_models(&conn, client_id)
        }

        pub fn create_custom_model(
            &self,
            req: crate::dto::workflows::UpsertCustomModelRequest,
        ) -> WpResult<crate::dto::workflows::CustomModelEntry> {
            let conn = self.conn()?;
            crate::workflows::create_custom_model(&conn, req)
        }

        pub fn update_custom_model(
            &self,
            id: &str,
            req: crate::dto::workflows::UpsertCustomModelRequest,
        ) -> WpResult<crate::dto::workflows::CustomModelEntry> {
            let conn = self.conn()?;
            crate::workflows::update_custom_model(&conn, id, req)
        }

        pub fn delete_custom_model(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::workflows::delete_custom_model(&conn, id)
        }

        pub fn list_custom_clients(
            &self,
        ) -> WpResult<Vec<crate::dto::workflows::CustomClientEntry>> {
            let conn = self.conn()?;
            crate::workflows::list_custom_clients(&conn)
        }

        pub fn get_custom_client(
            &self,
            id: &str,
        ) -> WpResult<crate::dto::workflows::CustomClientEntry> {
            let conn = self.conn()?;
            crate::workflows::get_custom_client(&conn, id)
        }

        pub fn create_custom_client(
            &self,
            req: crate::dto::workflows::UpsertCustomClientRequest,
        ) -> WpResult<crate::dto::workflows::CustomClientEntry> {
            let conn = self.conn()?;
            crate::workflows::create_custom_client(&conn, req)
        }

        pub fn update_custom_client(
            &self,
            id: &str,
            req: crate::dto::workflows::UpsertCustomClientRequest,
        ) -> WpResult<crate::dto::workflows::CustomClientEntry> {
            let conn = self.conn()?;
            crate::workflows::update_custom_client(&conn, id, req)
        }

        pub fn delete_custom_client(&self, id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::workflows::delete_custom_client(&conn, id)
        }

        pub fn sync_workflow(
            &self,
            workflow_id: &str,
            req: crate::dto::workflows::SyncWorkflowRequest,
        ) -> WpResult<crate::dto::workflows::SyncWorkflowResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::workflow::sync_workflow(
                &conn,
                &self.data_root,
                cfg.stale_days,
                &resolved,
                workflow_id,
                req,
            )
        }

        pub fn sync_workflow_with_roots(
            &self,
            roots: &ClientRootsConfig,
            workflow_id: &str,
            req: crate::dto::workflows::SyncWorkflowRequest,
        ) -> WpResult<crate::dto::workflows::SyncWorkflowResponse> {
            let cfg = self.config()?;
            let resolved = roots.resolve_with(&cfg);
            let conn = self.conn()?;
            crate::sync::workflow::sync_workflow(
                &conn,
                &self.data_root,
                cfg.stale_days,
                &resolved,
                workflow_id,
                req,
            )
        }

        pub fn workflow_sync_rollback(
            &self,
            req: SyncRollbackRequest,
        ) -> WpResult<SyncRollbackResponse> {
            let (resp, _) = self.workflow_sync_rollback_with_workflow_id(req)?;
            Ok(resp)
        }

        pub fn workflow_sync_rollback_with_workflow_id(
            &self,
            req: SyncRollbackRequest,
        ) -> WpResult<(SyncRollbackResponse, Option<String>)> {
            let conn = self.conn()?;
            crate::sync::workflow::workflow_sync_rollback_locked_with_workflow_id(
                &conn,
                &self.data_root,
                req,
            )
        }

        pub fn get_wf_skill_router_status(
            &self,
        ) -> WpResult<crate::dto::intelligence::WfSkillRouterStatusResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::workflow::get_wf_skill_router_status(&conn, &self.data_root, &resolved)
        }

        pub fn sync_wf_skill_router(
            &self,
            req: crate::dto::intelligence::SyncWfSkillRouterRequest,
        ) -> WpResult<crate::dto::intelligence::SyncWfSkillRouterResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::workflow::sync_wf_skill_router(&conn, &self.data_root, &resolved, req)
        }

        pub fn clear_all_workflows(
            &self,
        ) -> WpResult<crate::dto::workflows::ClearAllWorkflowsResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::workflow::clear_all_workflows(&conn, &self.data_root, &resolved)
        }

        pub fn get_codex_subagent_settings(
            &self,
        ) -> WpResult<crate::dto::workflows::CodexSubagentSettingsDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            crate::sync::codex_agents::read_codex_subagent_settings(&resolved)
        }

        pub fn update_codex_subagent_settings(
            &self,
            req: crate::dto::workflows::UpdateCodexSubagentSettingsRequest,
        ) -> WpResult<crate::dto::workflows::CodexSubagentSettingsDto> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::sync::codex_agents::update_codex_subagent_settings(
                &conn,
                &self.data_root,
                &resolved,
                req,
            )
        }

        pub fn build_workflow_launch_prompt(
            &self,
            workflow_id: &str,
            req: crate::dto::workflows::GenerateWorkflowLaunchPromptRequest,
        ) -> WpResult<crate::dto::workflows::WorkflowLaunchPromptResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::workflows::build_workflow_launch_prompt(
                &conn,
                &self.data_root,
                cfg.stale_days,
                cfg.context_budget_tokens,
                workflow_id,
                req,
            )
        }

        pub fn mcp_workflow_list(
            &self,
            input: crate::dto::mcp::WorkflowListInput,
        ) -> WpResult<crate::dto::mcp::WorkflowListOutput> {
            let conn = self.conn()?;
            crate::workflows::mcp_workflow_list(&conn, input)
        }

        pub fn mcp_workflow_get(
            &self,
            input: crate::dto::mcp::WorkflowGetInput,
        ) -> WpResult<crate::dto::mcp::WorkflowGetOutput> {
            let conn = self.conn()?;
            crate::workflows::mcp_workflow_get(&conn, input)
        }

        pub fn mcp_workflow_get_for_project(
            &self,
            input: crate::dto::mcp::WorkflowGetForProjectInput,
        ) -> WpResult<crate::dto::mcp::WorkflowGetForProjectOutput> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::workflows::mcp_workflow_get_for_project(&conn, cfg.stale_days, input)
        }

        pub fn parse_client_source_opt(
            raw: Option<&str>,
        ) -> Option<crate::dto::common::ClientSource> {
            let trimmed = raw?.trim();
            if trimmed.is_empty() {
                return None;
            }
            serde_json::from_value(serde_json::Value::String(trimmed.to_ascii_lowercase())).ok()
        }

        pub fn materialize_wf_skill_matches(
            &self,
            engine: &str,
            reason: String,
            ranked_items: Vec<(String, f64, Vec<String>)>,
            candidates: &[crate::skill_routing::RoutableSkillCandidate],
            limit: usize,
        ) -> WfSkillOutput {
            let max_items = limit.clamp(1, 5);
            let mut matches = Vec::new();
            for (idx, (slug, score, matched_terms)) in
                ranked_items.into_iter().take(max_items).enumerate()
            {
                let Some(cand) = candidates.iter().find(|c| c.slug == slug) else {
                    continue;
                };
                let cand_path = std::path::PathBuf::from(&cand.source_dir);
                let (skill_md, companion_files) = if idx < 2 && score >= 0.35 {
                    match crate::skill_routing::load_skill_content_and_companions(&cand_path) {
                        Some((body, files)) => (Some(body), files),
                        None => (None, Vec::new()),
                    }
                } else {
                    (None, Vec::new())
                };
                matches.push(WfSkillMatch {
                    slug: cand.slug.clone(),
                    name: cand.name.clone(),
                    description: cand.description.clone(),
                    routing_mode: format!("{:?}", cand.routing_mode).to_ascii_lowercase(),
                    score,
                    matched_terms,
                    skill_md,
                    companion_files,
                    skill_path: cand_path.to_string_lossy().into_owned(),
                });
            }
            WfSkillOutput {
                engine: engine.to_string(),
                reason,
                matches,
                fallback_error: None,
            }
        }

        pub fn mcp_wf_skill_local(&self, input: WfSkillInput) -> WpResult<WfSkillOutput> {
            let task = input.task.trim();
            if task.is_empty() {
                return Err(WpError::Validation("task cannot be empty".to_string()));
            }
            let limit = input.limit.unwrap_or(2).clamp(1, 5);
            let include_pinned = input.include_pinned.unwrap_or(true);
            let client_filter = Self::parse_client_source_opt(input.client.as_deref());
            let candidates = self.collect_routable_skills(include_pinned)?;
            let sim =
                crate::skill_intel::rank_skill_candidates_local(task, &candidates, client_filter);
            let ranked_items: Vec<(String, f64, Vec<String>)> = sim
                .matches
                .into_iter()
                .map(|m| (m.slug, m.score, m.matched_terms))
                .collect();
            let reason = if ranked_items.is_empty() {
                "No skills matched task keywords locally.".to_string()
            } else {
                format!(
                    "Matched {} skill(s) locally by task/description overlap.",
                    ranked_items.len().min(limit)
                )
            };
            Ok(self.materialize_wf_skill_matches(
                "local_keyword",
                reason,
                ranked_items,
                &candidates,
                limit,
            ))
        }

        pub fn mcp_wf_context(&self, input: WfContextInput) -> WpResult<WfContextOutput> {
            let scope = input
                .scope
                .as_deref()
                .unwrap_or("auto")
                .trim()
                .to_ascii_lowercase();
            let limit = input.limit.unwrap_or(10).clamp(1, 100);
            let project_arg = input
                .project
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let query_arg = input
                .query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let parse_memory_scope =
                |raw: Option<&str>| -> WpResult<crate::dto::mcp::MemorySearchScope> {
                    match raw.map(str::trim).filter(|s| !s.is_empty()) {
                        None => Ok(crate::dto::mcp::MemorySearchScope::All),
                        Some(v) => serde_json::from_value(serde_json::Value::String(
                            v.to_ascii_lowercase(),
                        ))
                        .map_err(|_| WpError::Validation(format!("invalid memory_scope: {v}"))),
                    }
                };

            match scope.as_str() {
                "project" => {
                    let project_slug_or_path = project_arg
                        .ok_or_else(|| {
                            WpError::Validation("project is required for scope=project".to_string())
                        })?
                        .to_string();
                    let project_context =
                        Some(self.get_project_context(GetProjectContextInput {
                            project_slug_or_path,
                        })?);
                    Ok(WfContextOutput {
                        mode: "project".to_string(),
                        project_context,
                        memory: None,
                        workflow_brief: None,
                    })
                }
                "workflow" => {
                    let workflow_brief = Some(self.get_workflow_brief(
                        crate::dto::mcp::GetWorkflowBriefInput {
                            project_slug_or_path: project_arg.map(str::to_string),
                            include_experiences: Some(true),
                            include_skill_hints: Some(true),
                        },
                    )?);
                    Ok(WfContextOutput {
                        mode: "workflow".to_string(),
                        project_context: None,
                        memory: None,
                        workflow_brief,
                    })
                }
                "memory" => {
                    let query = query_arg
                        .ok_or_else(|| {
                            WpError::Validation("query is required for scope=memory".to_string())
                        })?
                        .to_string();
                    let mem_scope = parse_memory_scope(input.memory_scope.as_deref())?;
                    let resolved_project_id = if let Some(p) = project_arg {
                        let cfg = self.config()?;
                        let conn = self.conn()?;
                        crate::projects::resolve_project(&conn, cfg.stale_days, p)
                            .ok()
                            .map(|dto| dto.id)
                    } else {
                        None
                    };
                    let memory = Some(self.search_memory(SearchMemoryInput {
                        query,
                        scope: Some(mem_scope),
                        project_id: resolved_project_id,
                        limit: Some(limit),
                    })?);
                    Ok(WfContextOutput {
                        mode: "memory".to_string(),
                        project_context: None,
                        memory,
                        workflow_brief: None,
                    })
                }
                "auto" => {
                    if project_arg.is_none() && query_arg.is_none() {
                        return Err(WpError::Validation(
                            "provide project and/or query when scope=auto".to_string(),
                        ));
                    }
                    let project_context = if let Some(p) = project_arg {
                        Some(self.get_project_context(GetProjectContextInput {
                            project_slug_or_path: p.to_string(),
                        })?)
                    } else {
                        None
                    };
                    let workflow_brief = if project_arg.is_some() {
                        self.get_workflow_brief(crate::dto::mcp::GetWorkflowBriefInput {
                            project_slug_or_path: project_arg.map(str::to_string),
                            include_experiences: Some(true),
                            include_skill_hints: Some(true),
                        })
                        .ok()
                    } else {
                        None
                    };
                    let memory = if let Some(q) = query_arg {
                        let mem_scope = parse_memory_scope(input.memory_scope.as_deref())?;
                        let pid = project_context.as_ref().map(|c| c.project.id.clone());
                        Some(self.search_memory(SearchMemoryInput {
                            query: q.to_string(),
                            scope: Some(mem_scope),
                            project_id: pid,
                            limit: Some(limit),
                        })?)
                    } else {
                        None
                    };
                    Ok(WfContextOutput {
                        mode: "auto".to_string(),
                        project_context,
                        memory,
                        workflow_brief,
                    })
                }
                other => Err(WpError::Validation(format!(
                    "unsupported wf_context scope '{other}'; expected auto|project|memory|workflow"
                ))),
            }
        }

        pub fn mcp_wf_record(
            &self,
            input: WfRecordInput,
            matched_project_id: Option<String>,
        ) -> WpResult<serde_json::Value> {
            let kind = input.kind.trim().to_ascii_lowercase();
            match kind.as_str() {
                "idea" => {
                    let project_raw = input
                        .project
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let (resolved_project_id, project_hint) = if let Some(id) = matched_project_id {
                        (Some(id), None)
                    } else if let Some(p) = project_raw {
                        let cfg = self.config()?;
                        let conn = self.conn()?;
                        match crate::projects::resolve_project(&conn, cfg.stale_days, p) {
                            Ok(proj) => (Some(proj.id), None),
                            Err(_) => (None, Some(p.to_string())),
                        }
                    } else {
                        (None, None)
                    };
                    let content = input.content.or(input.summary);
                    let dto = self.create_idea(crate::dto::ideas::CreateIdeaRequest {
                        title: input.title,
                        body: None,
                        content,
                        tags: input.tags.unwrap_or_default(),
                        project_hint,
                        project_id: resolved_project_id,
                        auto_match_project: None,
                        source: Some("mcp".to_string()),
                        source_device: None,
                        remote_seq: None,
                    })?;
                    Ok(serde_json::to_value(dto)?)
                }
                "handoff" => {
                    let project_slug_or_path = input
                        .project
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            WpError::Validation("project is required for kind=handoff".to_string())
                        })?
                        .to_string();
                    let mut lines: Vec<String> = input
                        .summary_lines
                        .unwrap_or_default()
                        .into_iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if lines.is_empty() {
                        if let Some(summary) = input
                            .summary
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            lines = summary
                                .lines()
                                .map(|l| {
                                    l.trim()
                                        .trim_start_matches(['-', '*', ' '])
                                        .trim()
                                        .to_string()
                                })
                                .filter(|l| !l.is_empty())
                                .collect();
                        }
                    }
                    if lines.is_empty() {
                        return Err(WpError::Validation(
                            "summary or summary_lines is required for kind=handoff".to_string(),
                        ));
                    }
                    while lines.len() < 3 {
                        if lines.len() == 1 {
                            if let Some(next) = input
                                .next_action
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                lines.push(format!("Next: {next}"));
                            } else {
                                lines.push("Status recorded via wf_record.".to_string());
                            }
                        } else if let Some(dec) = input
                            .decision
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            lines.push(format!("Decision: {dec}"));
                        } else {
                            lines.push("No blocking issues reported.".to_string());
                        }
                    }
                    if lines.len() > 5 {
                        lines.truncate(5);
                    }
                    let client_source = input
                        .client
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("mcp")
                        .to_string();
                    let out = self.handoff_update(HandoffUpdateInput {
                        project_slug_or_path,
                        summary_lines: lines,
                        next_action: input.next_action,
                        client_source,
                        decision: input.decision,
                        context: None,
                    })?;
                    Ok(serde_json::to_value(out)?)
                }
                "verification" => {
                    let project_slug_or_path = input
                        .project
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            WpError::Validation(
                                "project is required for kind=verification".to_string(),
                            )
                        })?
                        .to_string();
                    let check_kind_raw = input
                        .check_kind
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("test");
                    let check_kind = serde_json::from_value(serde_json::Value::String(
                        check_kind_raw.to_ascii_lowercase(),
                    ))
                    .map_err(|_| {
                        WpError::Validation(format!("invalid check_kind: {check_kind_raw}"))
                    })?;
                    let status_raw = input
                        .status
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            WpError::Validation(
                                "status is required for kind=verification".to_string(),
                            )
                        })?;
                    let status = serde_json::from_value(serde_json::Value::String(
                        status_raw.to_ascii_lowercase(),
                    ))
                    .map_err(|_| WpError::Validation(format!("invalid status: {status_raw}")))?;
                    let out =
                        self.mcp_record_verification(crate::dto::mcp::RecordVerificationInput {
                            project_slug_or_path,
                            commit_sha: input.commit_sha,
                            branch: input.branch,
                            check_kind,
                            status,
                            label: input.label,
                            command: input.command,
                            exit_code: input.exit_code,
                            summary: input.summary,
                            log_excerpt: input.log_excerpt,
                        })?;
                    Ok(serde_json::to_value(out)?)
                }
                other => Err(WpError::Validation(format!(
                    "unsupported wf_record kind '{other}'; expected idea|handoff|verification"
                ))),
            }
        }

        pub fn mcp_wf_workflow_local_route(
            &self,
            task: &str,
            project_ref: Option<&str>,
        ) -> WpResult<WfWorkflowRouteOutput> {
            let task_trimmed = task.trim();
            if task_trimmed.is_empty() {
                return Err(WpError::Validation("task cannot be empty".to_string()));
            }
            let workflows = self.list_workflows(None)?;
            if workflows.is_empty() {
                return Ok(WfWorkflowRouteOutput {
                    engine: "local_heuristic".to_string(),
                    workflow_id: None,
                    workflow_name: None,
                    recommended_client: None,
                    reason: "No workflows configured yet; create or bind a workflow first.".to_string(),
                    next_step: "Open Work Flow > Workflows to create a workflow, or call wf_context for project status.".to_string(),
                });
            }
            let cfg = self.config()?;
            let conn = self.conn()?;
            let bound_ids: std::collections::HashSet<String> = project_ref
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|p| crate::projects::resolve_project(&conn, cfg.stale_days, p).ok())
                .map(|proj| {
                    workflows
                        .iter()
                        .filter(|w| w.bound_project_ids.iter().any(|b| b == &proj.id))
                        .map(|w| w.id.clone())
                        .collect()
                })
                .unwrap_or_default();

            let tokens: Vec<String> = task_trimmed
                .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() >= 2)
                .collect();

            let mut best: Option<(i32, &crate::dto::workflows::WorkflowConfig)> = None;
            for wf in &workflows {
                let mut score: i32 = if bound_ids.contains(&wf.id) { 20 } else { 0 };
                let haystack = format!(
                    "{} {} {} {} {} {}",
                    wf.name,
                    wf.description,
                    wf.planner.client_id,
                    wf.planner.model_id,
                    wf.planner.responsibility,
                    wf.subagents
                        .iter()
                        .map(|s| format!("{} {}", s.name, s.responsibility))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
                .to_ascii_lowercase();
                for tok in &tokens {
                    if haystack.contains(tok) {
                        score += 5;
                    }
                }
                if !wf.bound_project_ids.is_empty() {
                    score += 1;
                }
                if best.map(|(s, _)| score > s).unwrap_or(true) {
                    best = Some((score, wf));
                }
            }

            let (_, chosen) = best.expect("workflows non-empty");
            Ok(WfWorkflowRouteOutput {
                engine: "local_heuristic".to_string(),
                workflow_id: Some(chosen.id.clone()),
                workflow_name: Some(chosen.name.clone()),
                recommended_client: Some(chosen.planner.client_id.clone()),
                reason: if bound_ids.contains(&chosen.id) {
                    format!(
                        "Selected project-bound workflow '{}' led by client '{}'.",
                        chosen.name, chosen.planner.client_id
                    )
                } else {
                    format!(
                        "Matched workflow '{}' led by client '{}' via local keyword heuristics.",
                        chosen.name, chosen.planner.client_id
                    )
                },
                next_step: format!(
                    "Call wf_workflow(action=\"get\", workflow_id=\"{}\") or action=\"verify\" before dispatching.",
                    chosen.id
                ),
            })
        }

        pub fn mcp_wf_workflow_sync(&self, input: WfWorkflowInput) -> WpResult<serde_json::Value> {
            let action = input.action.trim().to_ascii_lowercase();
            match action.as_str() {
                "route" => {
                    let task = input
                        .task
                        .as_deref()
                        .or(input.task_prompt.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            WpError::Validation("task is required for action=route".to_string())
                        })?;
                    let out = self.mcp_wf_workflow_local_route(task, input.project.as_deref())?;
                    Ok(serde_json::to_value(out)?)
                }
                "list" => {
                    let resolved_pid = if let Some(p) = input.project.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let cfg = self.config()?;
                        let conn = self.conn()?;
                        crate::projects::resolve_project(&conn, cfg.stale_days, p)
                            .map(|dto| dto.id)
                            .ok()
                            .or_else(|| Some(p.to_string()))
                    } else {
                        None
                    };
                    let mut out = self.mcp_workflow_list(crate::dto::mcp::WorkflowListInput {
                        project_id: resolved_pid,
                    })?;
                    if let Some(c) = input.client.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let c_low = c.to_ascii_lowercase();
                        out.workflows
                            .retain(|w| w.planner.client_id.eq_ignore_ascii_case(&c_low));
                        out.total = out.workflows.len();
                    }
                    Ok(serde_json::to_value(out)?)
                }
                "get" => {
                    if let Some(wid) = input.workflow_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let out = self.mcp_workflow_get(crate::dto::mcp::WorkflowGetInput {
                            workflow_id: wid.to_string(),
                        })?;
                        Ok(serde_json::to_value(out)?)
                    } else if let Some(p) = input.project.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let out = self.mcp_workflow_get_for_project(
                            crate::dto::mcp::WorkflowGetForProjectInput {
                                project_id: None,
                                project_path: None,
                                project_slug_or_path: Some(p.to_string()),
                            },
                        )?;
                        Ok(serde_json::to_value(out)?)
                    } else {
                        Err(WpError::Validation(
                            "workflow_id or project is required for action=get".to_string(),
                        ))
                    }
                }
                other => Err(WpError::Validation(format!(
                    "workflow action '{other}' requires async handler or is invalid (expected route|list|get|verify|dispatch)"
                ))),
            }
        }
    }
}

#[cfg(feature = "full")]
pub use core_facade::WpCore;
#[cfg(feature = "full")]
pub use handoffs::{HandoffSyncAdapter, NoopHandoffSyncAdapter};
#[cfg(feature = "full")]
pub use sync::ManagedBlockHandoffSyncAdapter;
