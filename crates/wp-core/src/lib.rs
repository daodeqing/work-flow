pub mod dto;
pub mod error;

#[cfg(feature = "full")]
pub mod analytics;
#[cfg(feature = "full")]
pub mod capsule;
#[cfg(feature = "full")]
pub mod config;
#[cfg(feature = "full")]
pub mod context;
#[cfg(feature = "full")]
pub mod db;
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
pub mod pipeline;
#[cfg(feature = "full")]
pub mod pipeline_gate;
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
pub mod search;
#[cfg(feature = "full")]
pub mod sessions;
#[cfg(feature = "full")]
pub mod skill_intel;
#[cfg(feature = "full")]
pub mod skill_workbench;
#[cfg(feature = "full")]
pub mod skills;
#[cfg(feature = "full")]
pub mod sync;
#[cfg(feature = "full")]
pub mod usage;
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
    };
    use crate::dto::ideas::{
        CreateIdeaRequest, IdeaDto, IncubateIdeaRequest, IncubateIdeaResponse, ListIdeasQuery,
        UpdateIdeaRequest,
    };
    use crate::dto::mcp::{
        CaptureIdeaInput, CaptureIdeaOutput, GetProjectContextInput, GetProjectContextOutput,
        HandoffUpdateInput, HandoffUpdateOutput, SearchMemoryInput, SearchMemoryOutput,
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
        AppSettingsDto, RelayIdeaDto, RelaySyncRequest, RelaySyncResponse, RelaySyncResultDto,
        UpdateSettingsRequest,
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
        DeleteWorkbenchSkillQuery, InstructionsOverviewResponse, ManagedSkillDetailDto,
        SkillWorkbenchDetailQuery, SkillWorkbenchListQuery, SkillWorkbenchListResponse,
        SkillWorkbenchMutationResponse, SyncInstructionsRequest, SyncInstructionsResponse,
        SyncWorkbenchSkillRequest, UpdateClientInstructionRequest, UpsertWorkbenchSkillRequest,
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
            crate::skill_workbench::list_workbench_skills(&self.data_root, &resolved, query)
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

        pub fn sync_client_instructions(
            &self,
            req: SyncInstructionsRequest,
        ) -> WpResult<SyncInstructionsResponse> {
            let cfg = self.config()?;
            let resolved = self.effective_client_roots(&cfg);
            let conn = self.conn()?;
            crate::instructions::sync_client_instructions(&conn, &self.data_root, &resolved, req)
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
            crate::sync::sync_rollback(&conn, req)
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
            crate::sync::mcp::mcp_rollback(&conn, req)
        }

        // --- Read-Only Session Log Indexer & Search (F17) ---
        pub fn index_sessions(&self, req: IndexSessionsRequest) -> WpResult<IndexSessionsResponse> {
            let cfg = self.config()?;
            let roots = SessionSourceRoots::from_client_roots(
                self.effective_client_roots_config(&cfg),
                &cfg,
            );
            let conn = self.conn()?;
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

        pub fn auto_match_projects_to_github(
            &self,
            repos: &[GitHubRepoItemDto],
        ) -> WpResult<GitHubAutoMatchResponse> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::github::auto_match_projects_to_github(&conn, cfg.stale_days, repos)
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

        pub fn compute_idea_radar(
            &self,
        ) -> WpResult<crate::dto::intelligence::IdeaRadarResponseDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::friction::compute_idea_radar(&conn, cfg.stale_days)
        }

        pub fn search_session_snippets(
            &self,
            query: crate::dto::intelligence::SnippetSearchQuery,
        ) -> WpResult<Vec<crate::dto::intelligence::SessionSnippetHitDto>> {
            let conn = self.conn()?;
            crate::friction::search_session_snippets(&conn, query)
        }

        pub fn triage_error(
            &self,
            req: crate::dto::intelligence::ErrorTriageRequest,
        ) -> WpResult<crate::dto::intelligence::ErrorTriageResponseDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::friction::triage_error(&conn, &self.data_root, cfg.stale_days, req)
        }

        pub fn scan_project_secrets(
            &self,
            project_id_or_slug: &str,
        ) -> WpResult<crate::dto::intelligence::SecretScanResponseDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::friction::scan_project_secrets(&conn, cfg.stale_days, project_id_or_slug)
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

        // --- Multi-Client Model-Agnostic Delivery Pipeline ---

        pub fn list_pipeline_roles(
            &self,
        ) -> WpResult<Vec<crate::dto::pipeline::PipelineRoleProfileDto>> {
            let conn = self.conn()?;
            crate::pipeline::list_role_profiles(&conn)
        }

        pub fn update_pipeline_role(
            &self,
            role_key: &str,
            req: crate::dto::pipeline::UpdateRoleProfileRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineRoleProfileDto> {
            let conn = self.conn()?;
            crate::pipeline::update_role_profile(&conn, role_key, req)
        }

        pub fn apply_pipeline_role_preset(
            &self,
            req: crate::dto::pipeline::ApplyRolePresetRequest,
        ) -> WpResult<Vec<crate::dto::pipeline::PipelineRoleProfileDto>> {
            let conn = self.conn()?;
            crate::pipeline::apply_role_preset(&conn, req)
        }

        pub fn list_pipeline_runs(
            &self,
            project_id: Option<&str>,
        ) -> WpResult<Vec<crate::dto::pipeline::PipelineRunDto>> {
            let conn = self.conn()?;
            crate::pipeline::list_runs(&conn, project_id)
        }

        pub fn create_pipeline_run(
            &self,
            req: crate::dto::pipeline::CreatePipelineRunRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineRunDetailDto> {
            let cfg = self.config()?;
            let conn = self.conn()?;
            crate::pipeline::create_run(&conn, cfg.stale_days, req)
        }

        pub fn get_pipeline_run(
            &self,
            run_id: &str,
        ) -> WpResult<crate::dto::pipeline::PipelineRunDetailDto> {
            let conn = self.conn()?;
            crate::pipeline::get_run_detail(&conn, run_id)
        }

        pub fn update_pipeline_run(
            &self,
            run_id: &str,
            req: crate::dto::pipeline::UpdatePipelineRunRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineRunDto> {
            let conn = self.conn()?;
            crate::pipeline::update_run(&conn, run_id, req)
        }

        pub fn delete_pipeline_run(&self, run_id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::pipeline::delete_run(&conn, run_id)
        }

        pub fn create_pipeline_slice(
            &self,
            run_id: &str,
            req: crate::dto::pipeline::CreatePipelineSliceRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::create_slice(&conn, run_id, req)
        }

        pub fn update_pipeline_slice(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::UpdatePipelineSliceRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::update_slice(&conn, slice_id, req)
        }

        pub fn delete_pipeline_slice(&self, slice_id: &str) -> WpResult<()> {
            let conn = self.conn()?;
            crate::pipeline::delete_slice(&conn, slice_id)
        }

        pub fn commit_pipeline_slice_plan(
            &self,
            slice_id: &str,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::commit_plan_to_base(&conn, slice_id)
        }

        pub fn record_pipeline_design_decision(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::RecordDesignDecisionRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::record_design_decision(&conn, slice_id, req)
        }

        pub fn create_pipeline_slice_worktree(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::CreateSliceWorktreeRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::create_slice_worktree(&conn, slice_id, req)
        }

        pub fn submit_pipeline_slice_evidence(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::SubmitSliceEvidenceRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::submit_slice_evidence(&conn, slice_id, req)
        }

        pub fn submit_pipeline_slice_review(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::SubmitSliceReviewRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineReviewDto> {
            let conn = self.conn()?;
            crate::pipeline::submit_slice_review(&conn, slice_id, req)
        }

        pub fn request_pipeline_slice_rework(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::RequestSliceReworkRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::request_slice_rework(&conn, slice_id, req)
        }

        pub fn preview_pipeline_merge_dry_run(
            &self,
            slice_id: &str,
        ) -> WpResult<crate::dto::pipeline::MergeDryRunDto> {
            let conn = self.conn()?;
            crate::pipeline::preview_merge_dry_run(&conn, slice_id)
        }

        pub fn submit_pipeline_main_verify(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::SubmitMainVerifyRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::submit_main_verify(&conn, slice_id, req)
        }

        pub fn merge_and_archive_pipeline_slice(
            &self,
            slice_id: &str,
            req: crate::dto::pipeline::MergeArchiveSliceRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::merge_and_archive_slice(&conn, slice_id, req)
        }

        pub fn revert_pipeline_merged_slice(
            &self,
            slice_id: &str,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::revert_merged_slice(&conn, slice_id)
        }

        pub fn find_pipeline_worktree_sessions(
            &self,
            slice_id: &str,
        ) -> WpResult<Vec<crate::dto::pipeline::WorktreeSessionCandidateDto>> {
            let conn = self.conn()?;
            crate::pipeline::find_candidate_worktree_sessions(&conn, slice_id)
        }

        pub fn submit_pipeline_run_audit(
            &self,
            run_id: &str,
            req: crate::dto::pipeline::SubmitRunAuditRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineReviewDto> {
            let conn = self.conn()?;
            crate::pipeline::submit_run_audit(&conn, run_id, req)
        }

        pub fn triage_pipeline_review(
            &self,
            review_id: &str,
            req: crate::dto::pipeline::TriageReviewRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineReviewDto> {
            let conn = self.conn()?;
            crate::pipeline::triage_audit_review(&conn, review_id, req)
        }

        pub fn spawn_pipeline_cleanup_slice(
            &self,
            review_id: &str,
            req: crate::dto::pipeline::SpawnCleanupSliceRequest,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::spawn_cleanup_slice(&conn, review_id, req)
        }

        pub fn get_pipeline_guardrail_template(
            &self,
            client: &str,
        ) -> WpResult<crate::dto::pipeline::GuardrailTemplateDto> {
            crate::pipeline::get_guardrail_template(client)
        }

        // --- 5 Cross-Client Pipeline MCP Handlers ---

        pub fn pipeline_get_routing(
            &self,
            input: crate::dto::mcp::PipelineGetRoutingInput,
        ) -> WpResult<crate::dto::mcp::PipelineGetRoutingOutput> {
            let conn = self.conn()?;
            let roles = crate::pipeline::list_role_profiles(&conn)?;
            let runs = crate::pipeline::list_runs(&conn, input.project_id.as_deref())?;
            Ok(crate::dto::mcp::PipelineGetRoutingOutput { roles, runs })
        }

        pub fn pipeline_get_contract(
            &self,
            input: crate::dto::mcp::PipelineGetContractInput,
        ) -> WpResult<crate::dto::mcp::PipelineGetContractOutput> {
            let conn = self.conn()?;
            let slice = crate::pipeline::get_slice_dto(&conn, &input.slice_id)?;
            let run = crate::pipeline::get_run_detail(&conn, &slice.run_id)?.run;
            let roles = crate::pipeline::list_role_profiles(&conn)?;
            Ok(crate::dto::mcp::PipelineGetContractOutput { run, slice, roles })
        }

        pub fn pipeline_submit_evidence(
            &self,
            input: crate::dto::mcp::PipelineSubmitEvidenceInput,
        ) -> WpResult<crate::dto::pipeline::PipelineSliceDto> {
            let conn = self.conn()?;
            crate::pipeline::submit_slice_evidence(
                &conn,
                &input.slice_id,
                crate::dto::pipeline::SubmitSliceEvidenceRequest {
                    command: input.command,
                    exit_code: input.exit_code,
                    output_excerpt: input.output_excerpt,
                    implementer_client: input.implementer_client,
                    implementer_model: input.implementer_model,
                    implementer_session_id: input.implementer_session_id,
                    waive_preflight_reason: input.waive_preflight_reason,
                },
            )
        }

        pub fn pipeline_submit_review(
            &self,
            input: crate::dto::mcp::PipelineSubmitReviewInput,
        ) -> WpResult<crate::dto::pipeline::PipelineReviewDto> {
            let conn = self.conn()?;
            crate::pipeline::submit_slice_review(
                &conn,
                &input.slice_id,
                crate::dto::pipeline::SubmitSliceReviewRequest {
                    review_kind: input.review_kind,
                    reviewer_role: input.reviewer_role,
                    reviewer_client: input.reviewer_client,
                    reviewer_model: input.reviewer_model,
                    reviewer_reasoning: input.reviewer_reasoning,
                    reviewer_session_id: input.reviewer_session_id,
                    reviewed_commit_sha: input.reviewed_commit_sha,
                    is_shadow: input.is_shadow,
                    verdict: input.verdict,
                    summary: input.summary,
                    findings: input.findings,
                    raw_report_markdown: input.raw_report_markdown,
                    duration_ms: None,
                },
            )
        }

        pub fn pipeline_record_decision(
            &self,
            input: crate::dto::mcp::PipelineRecordDecisionInput,
        ) -> WpResult<crate::dto::mcp::PipelineRecordDecisionOutput> {
            let conn = self.conn()?;
            let kind = input.decision_kind.trim().to_string();
            match kind.as_str() {
                "design_mockup" => {
                    let slice_id = input.slice_id.as_deref().ok_or_else(|| {
                        WpError::Validation("design_mockup decision requires slice_id".to_string())
                    })?;
                    let selected_option = input.selected_option.ok_or_else(|| {
                        WpError::Validation("design_mockup decision requires selected_option".to_string())
                    })?;
                    let slice = crate::pipeline::record_design_decision(
                        &conn,
                        slice_id,
                        crate::dto::pipeline::RecordDesignDecisionRequest {
                            selected_option,
                            decision_note: input.decision_note,
                        },
                    )?;
                    Ok(crate::dto::mcp::PipelineRecordDecisionOutput {
                        ok: true,
                        decision_kind: kind,
                        message: "Design mockup selection recorded".to_string(),
                        slice: Some(slice),
                        review: None,
                    })
                }
                "triage" => {
                    let review_id = input.review_id.as_deref().ok_or_else(|| {
                        WpError::Validation("triage decision requires review_id".to_string())
                    })?;
                    let updates = input.triage_updates.unwrap_or_default();
                    let rev = crate::pipeline::triage_audit_review(
                        &conn,
                        review_id,
                        crate::dto::pipeline::TriageReviewRequest { updates },
                    )?;
                    Ok(crate::dto::mcp::PipelineRecordDecisionOutput {
                        ok: true,
                        decision_kind: kind,
                        message: "Audit finding triage recorded".to_string(),
                        slice: None,
                        review: Some(rev),
                    })
                }
                "main_verify" => {
                    let slice_id = input.slice_id.as_deref().ok_or_else(|| {
                        WpError::Validation("main_verify decision requires slice_id".to_string())
                    })?;
                    let command = input.main_verify_command.ok_or_else(|| {
                        WpError::Validation("main_verify decision requires main_verify_command".to_string())
                    })?;
                    let exit_code = input.main_verify_exit_code.unwrap_or(-1);
                    let output_excerpt = input.main_verify_excerpt.unwrap_or_default();
                    let slice = crate::pipeline::submit_main_verify(
                        &conn,
                        slice_id,
                        crate::dto::pipeline::SubmitMainVerifyRequest {
                            command,
                            exit_code,
                            output_excerpt,
                            ui_verified: input.ui_verified,
                        },
                    )?;
                    Ok(crate::dto::mcp::PipelineRecordDecisionOutput {
                        ok: true,
                        decision_kind: kind,
                        message: "Main branch verification recorded".to_string(),
                        slice: Some(slice),
                        review: None,
                    })
                }
                other => Err(WpError::Validation(format!(
                    "Unsupported decision_kind '{other}' (expected design_mockup, triage, or main_verify)"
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
