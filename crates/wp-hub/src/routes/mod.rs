pub mod git_ctx;
pub mod github;
pub mod health;
pub mod ideas;
pub mod intelligence;
pub mod mcp_http;
pub mod omarchy;
pub mod projects;
pub mod sessions;
pub mod settings;
pub mod sync_skills;
pub mod usage;
pub mod workflows;

use axum::routing::{get, post};
use axum::Router;

use crate::error::ApiError;
use crate::state::AppState;

pub fn api_v1_router() -> Router<AppState> {
    Router::new()
        // Health & SSE
        .route("/health", get(health::health))
        .route("/events", get(health::events))
        // Omarchy live theme integration
        .route("/theme/omarchy", get(omarchy::get_omarchy_theme))
        .route("/theme/omarchy/notify", post(omarchy::notify_omarchy_theme))
        // Ideas
        .route("/ideas", get(ideas::list_ideas).post(ideas::create_idea))
        .route(
            "/ideas/{id}",
            get(ideas::get_idea)
                .patch(ideas::update_idea)
                .delete(ideas::delete_idea),
        )
        .route("/ideas/{id}/incubate", post(ideas::incubate_idea))
        // Projects, Discovery, Import, Analytics, Review, Capsule & Open-Dir
        .route(
            "/projects",
            get(projects::list_projects).post(projects::create_project),
        )
        .route("/projects/discover", get(projects::discover_projects))
        .route("/projects/import", post(projects::import_projects))
        .route(
            "/projects/{id}",
            get(projects::get_project)
                .patch(projects::update_project)
                .delete(projects::delete_project),
        )
        .route("/projects/{id}/analytics", get(projects::project_analytics))
        .route("/analytics/global", get(projects::global_analytics))
        .route("/achievements/recent", get(projects::global_shipped_pulse))
        .route("/projects/{id}/progress", get(projects::project_progress))
        .route(
            "/projects/{id}/github/sync",
            post(github::sync_project_github),
        )
        .route("/github/status", get(github::get_status))
        .route("/github/auth-options", get(github::get_auth_options))
        .route("/github/oauth/start", post(github::start_oauth))
        .route(
            "/github/oauth/status/{flow_id}",
            get(github::get_oauth_status),
        )
        .route("/github/oauth/cancel/{flow_id}", post(github::cancel_oauth))
        .route("/github/connect-gh-cli", post(github::connect_gh_cli))
        .route(
            "/github/token",
            axum::routing::put(github::save_token).delete(github::clear_token),
        )
        .route("/github/repos", get(github::list_repos))
        .route("/github/auto-match", post(github::auto_match))
        .route("/github/import", post(github::import_repos))
        .route(
            "/github/repos/{owner}/{repo}/pulls/{number}",
            get(github::get_pr_detail),
        )
        .route(
            "/github/repos/{owner}/{repo}/runner-token",
            post(github::create_runner_token),
        )
        .route(
            "/github/repos/{owner}/{repo}/actions/runs",
            get(github::list_actions_runs),
        )
        .route(
            "/github/repos/{owner}/{repo}/actions/dispatch",
            post(github::dispatch_actions_workflow),
        )
        .route(
            "/projects/{id}/milestones",
            get(projects::list_milestones).post(projects::create_milestone),
        )
        .route(
            "/projects/{id}/milestones/template",
            post(projects::apply_milestone_template),
        )
        .route(
            "/milestones/{id}",
            axum::routing::patch(projects::update_milestone).delete(projects::delete_milestone),
        )
        .route(
            "/projects/{id}/verifications",
            get(projects::list_verifications).post(projects::record_verification),
        )
        .route("/projects/{id}/review", get(projects::project_review))
        .route("/projects/{id}/changelog", post(projects::export_changelog))
        .route("/projects/{id}/capsule", get(projects::project_capsule))
        .route("/projects/{id}/open-dir", post(projects::open_dir))
        .route("/projects/{id}/context", get(projects::project_context))
        .route("/projects/{id}/handoffs", get(projects::project_handoffs))
        .route("/handoffs", post(projects::create_handoff))
        // Git & Context
        .route("/projects/{id}/git/status", get(git_ctx::git_status))
        .route("/projects/{id}/git/snapshot", post(git_ctx::git_snapshot))
        .route("/projects/{id}/git/wip", post(git_ctx::git_wip))
        .route(
            "/projects/{id}/git/wip-rollback",
            post(git_ctx::git_wip_rollback),
        )
        .route(
            "/projects/{id}/git/head-rollback",
            post(git_ctx::git_head_rollback),
        )
        .route(
            "/projects/{id}/context-health",
            get(git_ctx::context_health),
        )
        .route("/projects/{id}/slim", post(git_ctx::slim_context))
        .route("/projects/{id}/promote", post(git_ctx::promote_knowledge))
        // Skills Workbench, Live Instructions, Prompts, Rules, Sync & MCP Registration
        .route(
            "/skills/workbench",
            get(sync_skills::list_skills_workbench).post(sync_skills::upsert_skill_workbench),
        )
        .route(
            "/skills/workbench/batch-delete",
            post(sync_skills::batch_delete_skills_workbench),
        )
        .route(
            "/skills/workbench/{slug}/sync",
            post(sync_skills::sync_skill_workbench),
        )
        .route(
            "/skills/workbench/{slug}/backups",
            get(sync_skills::list_skill_backups),
        )
        .route(
            "/skills/workbench/{slug}/backups/{backup_id}/diff",
            get(sync_skills::diff_skill_backup),
        )
        .route(
            "/skills/workbench/{slug}/restore",
            post(sync_skills::restore_skill_backup),
        )
        .route(
            "/skills/workbench/{slug}",
            get(sync_skills::get_skill_workbench_detail)
                .delete(sync_skills::delete_skill_workbench),
        )
        .route("/instructions", get(sync_skills::get_instructions))
        .route("/instructions/sync", post(sync_skills::sync_instructions))
        .route(
            "/instructions/projects",
            get(sync_skills::list_project_agent_files)
                .put(sync_skills::update_project_agent_file)
                .delete(sync_skills::delete_project_agent_file),
        )
        .route(
            "/instructions/{client}",
            axum::routing::put(sync_skills::update_instruction),
        )
        .route(
            "/skills/discover",
            get(sync_skills::discover_skills_get).post(sync_skills::discover_skills),
        )
        .route("/skills/import", post(sync_skills::import_skills))
        .route("/skills/search", get(sync_skills::search_skills))
        .route(
            "/skills/install/preview",
            post(sync_skills::preview_skill_install),
        )
        .route("/skills/install", post(sync_skills::execute_skill_install))
        .route("/skills/route", post(sync_skills::route_skill))
        .route(
            "/skills/router-status",
            get(sync_skills::get_skill_router_status),
        )
        .route("/skills/sync-router", post(sync_skills::sync_skill_router))
        .route("/skills", get(sync_skills::list_skills))
        .route(
            "/prompts",
            get(sync_skills::list_prompts).post(sync_skills::create_prompt),
        )
        .route(
            "/prompts/{id}",
            axum::routing::patch(sync_skills::update_prompt).delete(sync_skills::delete_prompt),
        )
        .route(
            "/rules",
            get(sync_skills::get_rules).put(sync_skills::update_rules),
        )
        .route("/sync/preview", post(sync_skills::sync_preview))
        .route("/sync/apply", post(sync_skills::sync_apply))
        .route("/sync/rollback", post(sync_skills::sync_rollback))
        .route("/sync/watcher-status", get(sync_skills::get_watcher_status))
        .route("/sync/trigger", post(sync_skills::trigger_sync))
        .route("/sync/watcher", post(sync_skills::toggle_watcher))
        .route("/mcp/register", post(sync_skills::mcp_register))
        .route("/mcp/rollback", post(sync_skills::mcp_rollback))
        // Sessions & Memory Search
        .route("/sessions/index", post(sessions::index_sessions))
        .route("/sessions/search", get(sessions::search_sessions))
        .route("/sessions/export-zip", post(sessions::export_sessions_zip))
        .route("/sessions/{id}", get(sessions::get_session_detail))
        .route("/sessions/{id}/export", get(sessions::export_session_zip))
        .route("/memory/search", get(sessions::search_memory))
        // Settings & Relay Placeholder
        .route(
            "/settings",
            get(settings::get_settings).put(settings::update_settings),
        )
        .route("/decisions/test", post(settings::test_decisions_connection))
        .route("/decisions/usage", get(settings::get_decisions_usage))
        .route(
            "/decisions/usage/reset",
            post(settings::reset_decisions_usage),
        )
        .route(
            "/clients/diagnostics",
            get(settings::get_client_diagnostics),
        )
        .route(
            "/clients/diagnostics/dismiss",
            post(settings::dismiss_client_diagnostic).delete(settings::restore_client_diagnostic),
        )
        .route("/relay/sync-now", post(settings::relay_sync_now))
        // Read-Only Usage & Token Statistics (R3)
        .route("/usage/summary", get(usage::get_usage_summary))
        // Internal MCP Bridge for wp-mcp
        .route(
            "/internal/mcp/capture_idea",
            post(mcp_http::internal_capture_idea),
        )
        .route(
            "/internal/mcp/get_project_context",
            post(mcp_http::internal_get_project_context),
        )
        .route(
            "/internal/mcp/handoff_update",
            post(mcp_http::internal_handoff_update),
        )
        .route(
            "/internal/mcp/search_memory",
            post(mcp_http::internal_search_memory),
        )
        .route(
            "/internal/mcp/get_workflow_brief",
            post(mcp_http::internal_get_workflow_brief),
        )
        .route(
            "/internal/mcp/workflow_list",
            post(mcp_http::internal_workflow_list),
        )
        .route(
            "/internal/mcp/workflow_get",
            post(mcp_http::internal_workflow_get),
        )
        .route(
            "/internal/mcp/workflow_get_for_project",
            post(mcp_http::internal_workflow_get_for_project),
        )
        .route(
            "/internal/mcp/workflow_discover_clients",
            post(mcp_http::internal_workflow_discover_clients),
        )
        .route(
            "/internal/mcp/workflow_verify",
            post(mcp_http::internal_workflow_verify),
        )
        .route(
            "/internal/mcp/workflow_dispatch_subagent",
            post(mcp_http::internal_workflow_dispatch_subagent),
        )
        .route(
            "/internal/mcp/project_record_verification",
            post(mcp_http::internal_record_verification),
        )
        .route("/internal/mcp/wf_skill", post(mcp_http::internal_wf_skill))
        .route(
            "/internal/mcp/wf_context",
            post(mcp_http::internal_wf_context),
        )
        .route(
            "/internal/mcp/wf_record",
            post(mcp_http::internal_wf_record),
        )
        .route(
            "/internal/mcp/wf_workflow",
            post(mcp_http::internal_wf_workflow),
        )
        // Multi-Workflow Orchestration & Custom Models/Clients Registry
        .route(
            "/workflows/clients/discover",
            get(workflows::discover_clients),
        )
        .route(
            "/clients/codex/subagent-settings",
            get(workflows::get_codex_subagent_settings)
                .put(workflows::update_codex_subagent_settings),
        )
        .route(
            "/workflows",
            get(workflows::list_workflows).post(workflows::create_workflow),
        )
        .route(
            "/workflows/{id}",
            get(workflows::get_workflow)
                .put(workflows::update_workflow)
                .delete(workflows::delete_workflow),
        )
        .route("/workflows/{id}/clone", post(workflows::clone_workflow))
        .route(
            "/workflows/{id}/reset-builtin",
            post(workflows::reset_builtin_workflow),
        )
        .route(
            "/workflows/{id}/projects",
            axum::routing::put(workflows::set_workflow_projects),
        )
        .route(
            "/workflows/{id}/projects/{project_id}",
            post(workflows::bind_workflow_project).delete(workflows::unbind_workflow_project),
        )
        .route(
            "/projects/{project_id}/workflows",
            get(workflows::list_project_workflows),
        )
        .route("/workflows/{id}/sync", post(workflows::sync_workflow))
        .route(
            "/workflows/sync/rollback",
            post(workflows::sync_workflow_rollback),
        )
        .route("/workflows/clear-all", post(workflows::clear_all_workflows))
        .route(
            "/workflows/{id}/launch-prompt",
            post(workflows::launch_prompt),
        )
        .route("/workflows/{id}/verify", post(workflows::verify_workflow))
        .route(
            "/workflows/{id}/dispatch",
            post(workflows::dispatch_subagent),
        )
        .route(
            "/registry/models",
            get(workflows::list_custom_models).post(workflows::create_custom_model),
        )
        .route(
            "/registry/models/{id}",
            axum::routing::put(workflows::update_custom_model)
                .delete(workflows::delete_custom_model),
        )
        .route(
            "/registry/clients",
            get(workflows::list_custom_clients).post(workflows::create_custom_client),
        )
        .route(
            "/registry/clients/{id}",
            axum::routing::put(workflows::update_custom_client)
                .delete(workflows::delete_custom_client),
        )
        // Workflow Intelligence, Skill Reputation, Instructions Audit & Read-Only Advisor
        .route("/intelligence/habits", get(intelligence::get_habits))
        .route(
            "/intelligence/project-tags",
            get(intelligence::get_project_hover_tags),
        )
        .route(
            "/intelligence/experiences",
            get(intelligence::list_experiences).post(intelligence::create_experience),
        )
        .route(
            "/intelligence/experiences/{id}",
            axum::routing::patch(intelligence::patch_experience)
                .delete(intelligence::delete_experience),
        )
        .route(
            "/intelligence/work-modes",
            get(intelligence::list_work_modes).post(intelligence::upsert_work_mode),
        )
        .route(
            "/intelligence/work-modes/{id}/activate",
            post(intelligence::activate_work_mode),
        )
        .route(
            "/intelligence/work-modes/{id}",
            axum::routing::delete(intelligence::delete_work_mode),
        )
        .route(
            "/intelligence/sessions/resume-groups",
            get(intelligence::list_session_resume_groups),
        )
        .route(
            "/intelligence/skills/audit",
            get(intelligence::get_skills_audit),
        )
        .route(
            "/intelligence/skills/{slug}/refresh-reputation",
            post(intelligence::refresh_skill_reputation),
        )
        .route(
            "/intelligence/skills/{slug}/review",
            axum::routing::put(intelligence::upsert_skill_review),
        )
        .route(
            "/intelligence/skills/{slug}/routing",
            axum::routing::put(intelligence::update_skill_routing),
        )
        .route(
            "/intelligence/skills/routing/batch",
            post(intelligence::batch_update_skill_routing),
        )
        .route(
            "/intelligence/skills/simulate-trigger",
            post(intelligence::simulate_skill_trigger),
        )
        .route(
            "/intelligence/instructions/audit",
            get(intelligence::get_instructions_audit),
        )
        .route(
            "/intelligence/instructions/guardrail-template",
            get(intelligence::get_guardrail_template),
        )
        .route(
            "/intelligence/rules/resolve",
            post(intelligence::resolve_effective_rules),
        )
        .route("/mcp/inventory", get(intelligence::list_mcp_inventory))
        .route("/mcp/probe", post(intelligence::probe_mcp_server))
        .route(
            "/intelligence/snapshots",
            get(intelligence::list_snapshots).post(intelligence::create_snapshot),
        )
        .route(
            "/intelligence/snapshots/{id}/diff",
            get(intelligence::diff_snapshot),
        )
        .route("/intelligence/portfolio", get(intelligence::get_portfolio))
        .route(
            "/intelligence/projects/{id}/brief",
            get(intelligence::get_project_brief),
        )
        .route(
            "/intelligence/projects/{id}/worktrees",
            get(intelligence::get_project_worktrees),
        )
        .route(
            "/intelligence/projects/{id}/worktrees/open",
            post(intelligence::open_project_worktree),
        )
        .route("/intelligence/sanitize", post(intelligence::sanitize_text))
        .route(
            "/intelligence/error-triage",
            post(intelligence::triage_error),
        )
        .route(
            "/intelligence/advisor/context",
            post(intelligence::build_advisor_context),
        )
        .route(
            "/intelligence/advisor/reports",
            get(intelligence::list_advisor_reports).post(intelligence::create_advisor_report),
        )
        .route(
            "/intelligence/advisor/reports/{id}",
            axum::routing::patch(intelligence::patch_advisor_report)
                .delete(intelligence::delete_advisor_report),
        )
        .route(
            "/intelligence/advisor/conversations",
            get(intelligence::list_advisor_conversations)
                .post(intelligence::create_advisor_conversation),
        )
        .route(
            "/intelligence/advisor/conversations/{id}",
            axum::routing::delete(intelligence::delete_advisor_conversation),
        )
        .route(
            "/intelligence/advisor/conversations/{id}/messages",
            get(intelligence::list_advisor_messages).post(intelligence::append_advisor_message),
        )
        // Guard unknown /api/v1/* paths
        .fallback(api_not_found)
}

pub async fn api_not_found() -> ApiError {
    ApiError::not_found("API endpoint not found")
}
